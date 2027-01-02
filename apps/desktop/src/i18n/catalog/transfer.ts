import type { Tree } from "../core";

export const transfer = {
  title: "Transfer",
  shortcut: "Transfer",
  from: "From",
  to: "To",
  routeTo: "to",
  pick: { from: "Transfer from", to: "Transfer to" },
  swap: "Swap From and To",
  pools: { core: "Dash", mixing: "Mixing", mixed: "Mixed", shielded: "Shielded", platform: "Platform" },
  unknownBalance: "—",
  /** What a move can take of the balance, when not all of it: "14.80 of 17.04 DASH". */
  ofBalance: "{amount} of {balance}",
  /** Under the amount, when a move from Shielded can't take the whole balance at once: the most it can. */
  limitPerMove: "Up to {amount} per move",
  /** The same line's name for a screen reader: a tap fills the amount with that figure. */
  limitFill: "Fill up to {amount} per move",
  /** The same line once the amount holds what one move takes: what later moves would take of the rest. */
  limitRest: "Later moves: {amount}",
  /** A phone's ⓘ beside a route's one-line intro: how the move works. */
  how: {
    label: "How this works",
    title: "How this works",
    coreToShielded: "It shows as pending until it lands in Shielded, usually within a minute.",
    coreToPlatform: "It shows as pending until it lands in Platform, usually within a minute.",
  },
  /** An end's button: which end, its pool, its balance (or what it receives), and what the button does. */
  endLabel: "{end}: {pool}, {balance}. {pick}",
  balanceNotKnown: "balance not known",
  mixedIntro: "Transfer the coins this wallet can move from CoinJoin.",
  mixedToPlatform: "Move your CoinJoin funds to your Dash wallet before transferring to Platform.",
  mixedUnavailable: "No CoinJoin coins can be moved to this balance right now.",
  includeMixed: "Include mixed coins",
  includeMixedNote: "Mixed coins move first, in their own step. Spending them can link them to this wallet, so they lose some privacy.",
  includeMixedMaxOnly: "Mixed coins move in full: use Max, or enter no more than {amount}.",
  /** A Max that includes mixed coins takes none of them: their move would cost as much as it brings. */
  mixedStay: "Your mixed coins stay in CoinJoin: they're worth too little to pay for their move.",
  maxMixed: "Continue moves the {amount} of mixed coins first, in their own step. Then use Max again for the rest.",
  amountIn: "Amount ({unit})",
  max: "Max",
  wholeBalance: "This moves the spendable balance on your Platform addresses.",
  platformToCoreIntro: "Your Platform balance moves to your Dash wallet.",
  fee: "Fee about {fee} · You receive about {receive}",
  /** Platform → Shielded's form line: the quoted debit is the approval cap. */
  feeAtMost: "Fee up to {fee} · You receive about {receive}",
  /** A phone's: `fee` is "< $0.01", "$0.05" or "about 0.0011 DASH". */
  /** A phone's fee line: the fee alone; what arrives is on To's second line. */
  feePhone: "Fee {fee}",
  feePhoneAtMost: "Fee up to {fee}",
  quoting: "Working out the fee…",
  /** Under a transfer's progress once its call has run for a second (it may wait for the wallet's start-up). */
  preparing: "Preparing the transfer…",
  /** A network switch refused while a transfer waits for its wallet's start-up. */
  preparingBlocksClose: "A transfer in one of your wallets is still being prepared. Try again when it's done.",
  outcome: {
    sentToWallet: "Sent to Dash wallet",
    toWallet: "Your Dash wallet will receive {amount}.",
    networkFeePaid: "Network fee paid: {fee}",
    onItsWay: "On its way",
    arrivesInWallet: "About {amount} will arrive in your Dash wallet.",
    arrivesForRecipient: "About {amount} will arrive at the recipient’s address.",
    platformFeePaid: "Platform fee paid: {fee}",
    withdrawalMined: "Dash Platform confirmed the transfer. The funds arrive when the withdrawal is mined.",
    addedToShielded: "About {amount} was added to Shielded.",
    movedToPlatform: "Top Up",
    addedToPlatform: "{amount} was added to your Platform balance.",
    balance: "New balance {balance}",
    refreshing: "Updating your balance in the background.",
    details: "Details",
    done: "Done",
    txid: "Transaction ID",
    reference: "Transfer reference",
    copyTxid: "Copy transaction ID",
    copyReference: "Copy transfer reference",
    explorer: "View in explorer",
    explorerFailed: "Could not open the explorer.",
  },
  review: {
    /** The review's lead line, above what arrives. */
    hero: {
      you: { exact: "You’ll receive", about: "You’ll receive about", atLeast: "You’ll receive at least" },
      recipient: { exact: "The recipient will receive", about: "The recipient will receive about", atLeast: "The recipient will receive at least" },
    },
    /** The review's rows: From and To, every fee on one line (each fee's own label when there is one), and the
     * total that leaves From. `atMost`: a limit the charge stays within. */
    rows: {
      from: "From",
      to: "To",
      /** A phone's line for one fee. */
      fee: "Fee",
      fees: { exact: "Fees", about: "Fees, about", atMost: "Fees, up to" },
      total: "Total",
      totalAbout: "Total, about",
      totalAtMost: "Total, up to",
      /** A move out of Shielded in several steps, run one after another: how many. */
      steps: "Moves in",
    },
    /** The steps row's figure. */
    stepsCount: { one: "{count} step", other: "{count} steps" },
    /** A phone's short figure for an estimate, or one that drops digits: the exact one is a tap away. */
    approx: "≈ {amount}",
    /** The fees line's name for a screen reader: its label, then the fees. */
    feesLine: "{label}: {amount}",
    /** From, for the ends that are not one of `pools`. */
    sources: { mixed: "CoinJoin balance", identity: "Identity balance" },
    networkFee: "Network fee",
    networkFeeAbout: "Network fee, about",
    networkFeeAtMost: "Network fee, up to",
    platformFee: "Platform fee",
    platformFeeAbout: "Platform fee, about",
    platformFeeAtMost: "Platform fee, up to",
    poolFee: "Platform pool fee",
  },
  feeOnNextStep: "Fee shown on the next step",
  invalidAmount: "Enter an amount.",
  /** More than the source holds: its name ("Dash", "Shielded", "Platform") and its balance as From shows it. */
  moreThanBalance: "More than your {pool} balance ({amount})",
  why: { amount: "Enter an amount first.", max: "Working out the most you can move…" },
  /** Max from the Dash wallet (one lock of every coin it can spend, payments from contacts included, the fee out
   * of it): what it leaves there, before Confirm. */
  maxArriving: "{arriving} still arriving stays in your Dash wallet. Move it once it confirms.",
  /** Beside Max's amount in the Dash wallet: what Max leaves there, whatever holds it (coins the person locked, or an
   * unfinished payment). `amount` has its unit; it reads as dots while balances are hidden. */
  maxHeld: "{amount} stays in your Dash wallet because it's locked or held.",
  /** After `maxHeld`, only where the person locked coins themselves. */
  maxHeldUnlock: "You can unlock coins in Coin selection.",
  /** Why Max from the Dash wallet can't run. */
  maxLocked: "Max can't run: some coins in your Dash wallet are locked. Unlock them in Coin selection, then try Max again.",
  maxReserved: "Max can't run: some Dash is held by something unfinished. Finish it or wait, then try Max again.",
  maxDenomination: "Max can't run: your Dash wallet holds mixed coins, which Max keeps apart. Enter an amount instead.",
  maxUnavailable: "Max can't run: some Dash in your wallet is unavailable to this transfer. Enter an amount instead.",
  maxArrivingHeld: "Max can't run yet: some arriving Dash is held. Try Max again once it confirms.",
  /** `count` is how many coins Max would spend. */
  maxTooMany: "Max needs at most 50 coins; this wallet has {count}. Enter an amount instead.",
  maxMixing: "Max can't run while mixing. Stop mixing first, or enter an amount.",
  maxMoveRunning: "Another move of your coins is running. Try Max again when it's done.",
  maxChanged: "Your Dash wallet changed since this was worked out. Review the amount again.",
  /** Max from the Dash wallet below the smallest amount: `amount` is what Max can move, `min` the
   * smallest amount. */
  maxBelowMinimum: "Max can move only {amount}, which is less than the smallest amount, {min}.",
  /** Max from the Dash wallet can move nothing yet: its coins are still arriving (`arriving`, as `maxArriving`'s), and
   * once they've confirmed they would clear this route's smallest amount and the fee. */
  maxAllArriving: "Your Dash is still arriving ({arriving}). Max can move it once it's confirmed.",
  /** As `maxAllArriving`, but even once they've confirmed the coins wouldn't clear this route's smallest amount and the
   * fee. */
  maxArrivingTooSmall: "Your Dash is still arriving ({arriving}), and it's less than the smallest amount you can move.",
  maxArrivingCantMove: "Your Dash is still arriving ({arriving}), and Max can't move it as it is.",
  /** Max from the Dash wallet can move nothing, nothing is arriving, and every coin is a CoinJoin coin (as `mixedCore`). */
  maxNothing: "Max has nothing to move: your CoinJoin funds are kept apart from this transfer.",
  /** Max from the Dash wallet can move nothing, and nothing is arriving or left out. */
  maxEmpty: "There's nothing in your Dash wallet to move.",
  continue: "Continue",
  unsupported: "This move isn't available in the app yet. Move the funds to your Dash wallet first.",
  /** An Activity row whose group settled with no evidence of which payment or move went through. */
  status: {
    sent: "Sent",
    sending: "Sending…",
    /** A transfer on its way, in history: where it goes (with its Pending chip). */
    toShielded: "Shield",
    toPlatform: "Top Up",
    failed: "Transfer failed",
    settledUnknown: {
      title: "Settled with another payment or move",
      text: "Only one of this move and another one from the same Platform addresses went through. Check your Platform balance and Dash wallet before moving again.",
    },
  },
  /** Home's line for a transfer on its way to Shielded or Platform that needs the user: it failed, its
   * outcome is unknown (`checking`), or it is taking longer than it should (`late`). */
  pending: {
    failed: { shielded: "Couldn't add {amount} to Shielded", platform: "Couldn't add {amount} to Platform" },
    checking: { shielded: "Can't confirm {amount} reached Shielded", platform: "Can't confirm {amount} reached Platform" },
    late: { shielded: "{amount} to Shielded is taking longer than usual", platform: "{amount} to Platform is taking longer than usual" },
    tryAgain: "Try again",
    /** A payment to someone's Shielded address: the network used its Dash, and nothing shows yet that they got
     * it. It may well have arrived, so never say it failed, and never offer to send again. `line` is Home's
     * (`Hide` puts only that line away); `status` and `advice` are for the transfers and the payment's details.
     * `Address`: paid to an address, with no name to say. */
    unconfirmed: {
      line: "Can't confirm {name} got your {amount}. The Dash was used, so don't pay again before asking {name} if it arrived.",
      lineAddress: "Can't confirm your payment of {amount} arrived. The Dash was used, so don't pay again before asking the recipient.",
      hide: "Hide",
      /** Whom it paid, over `status` in the transfers: nothing is pending any more. */
      to: "Payment to {recipient}",
      status: "Not confirmed",
      advice: "The Dash was used, so don't pay again before asking {name} if it arrived.",
      adviceAddress: "The Dash was used, so don't pay again before asking the recipient if it arrived.",
    },
  },
  /** What a build keeps off on mainnet, each in place of its controls; `mainnetOffChip` beside the pool it can't reach. */
  platform: {
    mainnetOff: "This version can move and send from Platform addresses on test networks only.",
    mainnetOffChip: "Test networks only",
    /** In place of `mainnetOff` while the Platform addresses hold a balance. */
    mainnetHeld: "{amount} is on Platform. It's still yours, but this version can only move it on test networks.",
    /** In place of both while a payment or move made earlier holds the addresses: its exit is offered. */
    mainnetHeldExit: "An earlier payment or move from Platform hasn't finished. You can move these funds to your Dash wallet instead. Only one of the two can go through: if the move does, the earlier one doesn't.",
    /** `mainnetHeldExit` for a hold of `count` (2 or more) records. */
    mainnetHeldExitSeveral: "{count} payments or moves you made earlier from your Platform balance haven't finished, and DashPay Desktop can't tell yet whether they will go through. You can move what's on those Platform addresses to your Dash wallet instead. If one of them goes through first, its recipient is paid and this move fails. If this move goes through, none of them do, so whatever they paid for stays unpaid.",
    /** After `mainnetHeldExit` while the addresses outside the hold hold credits. */
    mainnetHeldExitRest: "The rest of your Platform balance, {rest}, is still yours. This version can only move it on test networks.",
    /** In place of `mainnetHeld` when Platform address transfers are disabled in Settings on a non-mainnet network. */
    settingsHeld: "{amount} is on Platform. It's still yours, but Platform address transfers are disabled in Settings for this network.",
    /** In place of `mainnetHeldExitRest` when Platform address transfers are disabled in Settings on a non-mainnet network. */
    settingsHeldExitRest: "The rest of your Platform balance, {rest}, is still yours. Platform address transfers are disabled in Settings for this network.",
  },
  none: {
    absent: "Shielded and Platform aren't available in this version.",
    inactive: "Shielded and Platform aren't available on this network yet.",
  },
  platformEmpty: "Nothing on your Platform addresses to move yet.",
  platformInactive: "Platform addresses are not active on this network yet.",
  noCoreBalance: "Nothing in your Dash wallet to move yet.",
  noCoreAvailable: "No Dash is available to move yet.",
  mixedCore: "Your CoinJoin funds are kept apart from this transfer.",
  /** Under the Mixed source, which shows Home's Mixed figure: what its move takes. */
  mixedMoves: "Takes all {amount} in CoinJoin, coins still mixing included. The fee comes out of it.",
  heldCore: "Your Dash is locked or held for another payment.",
  confirmingCore: "Your Dash is still confirming. You can move it in a moment.",
  loading: "Reading your balances…",
  /** Under From's figure while that balance is read again: the figure is the last one read on this device. */
  updating: "Still updating",
  /** In the same place for a balance that was never read on this device: it has no figure yet. */
  stillReading: "Still loading",
  /** In the same place once reading it failed: it is read again every few seconds. */
  readFailed: "Couldn't load. Trying again.",
  /** In the fee line, once a newer balance or fee no longer fits what was reviewed or approved. Nothing was sent. */
  changed: "Your balance or the fee changed. Nothing was sent. Check the amount, then continue.",
  /** The same for a withdrawal of the whole Platform balance, which has no amount to change. */
  changedWhole: "Your balance or the fee changed. Nothing was sent. Check the new figures, then continue.",
  /** On the review, when the last check before signing got no answer in time. */
  checkLate: "The last check took too long, so nothing was sent. Try again.",
  /** In Cancel's place while the transfer runs: it was pressed after the wallet had already approved the transfer. */
  cancelTooLate: "Too late to cancel. The transfer is already under way.",
  /** `what` is a route's name (`routeNames`). */
  running: "Running: {what}.",
  show: "Show",
  pauseMixing: "Pause mixing",
  routeNames: {
    coreToMixing: "Mix an amount",
    coreToPlatform: "Top Up",
    shieldedToCore: "Unshield",
    shieldedToPlatform: "Unshield",
    platformToCore: "Withdraw",
    platformToShielded: "Shield",
  },
  /** Platform → Shielded in one step (platform/shield.ts). */
  platformShield: {
    intro: "Move from your Platform balance into Shielded. The fee comes from your Platform balance.",
    quoting: "Working out the fee…",
    back: "Back",
    go: "Shield",
    running: { title: "Moving…", text: "Dash Platform confirms the move. You can close this: Activity shows it." },
    done: { title: "Shielded", text: "{amount} is in your Shielded balance after its next sync." },
    pending: { title: "Waiting for Dash Platform", text: "This move may still go through. Don't move this balance again until it's done." },
    refused: "Nothing was moved.",
    belowMinimum: "The least you can move to Shielded is {min}.",
    close: "Close",
  },

  /** Platform → Dash wallet (platform/move.ts). */
  move: {
    dust: "{amount} on your Platform addresses cannot be moved to your Dash wallet right now.",
    message: "Everything on Platform moves to your Dash wallet, to the address below.",
    rows: { taken: "Taken from Platform, about", fee: "Network fee, about", receive: "You receive about", to: "To your Dash wallet" },
    quoting: "Working out the fee…",
    quoteFailed: "The fee could not be worked out.",
    back: "Back",
    go: "Withdraw",
    running: { title: "Moving…", text: "Dash Platform confirms the move. You can close this: Activity shows it." },
    done: {
      title: "Withdrawn",
      text: "About {amount} is on its way to your Dash wallet.",
      textWithFee: "About {amount} is on its way to your Dash wallet. Network fee: {fee}.",
      debitOnly: "{taken} left your Platform addresses. Activity shows what arrives in your Dash wallet.",
      /** `debitOnly` when nothing says which member of its group went through. */
      debitUnknown: "{taken} left your Platform balance, for this move or another one from the same addresses. If it was this move, it shows in Activity once it arrives.",
    },
    checkingOutcome: { title: "Checking…", text: "Checking Activity for the result." },
    replaced: { title: "Replaced by a retry", text: "This move was replaced by a retry. Activity shows the retry." },
    /** The move is the way out of a payment from Platform that may still go through: only one of the two goes through. */
    exitSend: {
      line: "This payment of {amount} to {recipient} may still go through. Moving uses the same Platform funds to send to your Dash wallet instead, so only one of the two can go through. If the move goes through, {recipient} isn't paid, and the amount, less fees, goes to your Dash wallet.",
      done: "Moved to your Dash wallet. {recipient} wasn't paid.",
      lost: "The payment went through first, so {recipient} was paid. The move wasn't charged.",
    },
    /** The move is the way out of a cancel that may still go through, beside the move or payment it
     * cancels: only one of the three goes through. */
    exitCancel: {
      line: {
        move: "This cancel of {amount}, and the move it cancels, may still go through. Moving uses the same Platform funds to send to your Dash wallet instead, so only one of the three can go through. If this move goes through, neither of the others does, and the amount, less fees, goes to your Dash wallet.",
        payment:
          "This cancel of {amount}, and the payment to {recipient} it cancels, may still go through. Moving uses the same Platform funds to send to your Dash wallet instead, so only one of the three can go through. If this move goes through, neither of the others does, so {recipient} isn't paid, and the amount, less fees, goes to your Dash wallet.",
      },
      done: {
        move: "Moved to Dash wallet. The cancel and the earlier move didn't go through.",
        payment: "Moved to your Dash wallet. {recipient} wasn't paid.",
      },
      lostToCancel: {
        move: "The cancel went through first, so the amount is in your Platform balance, minus its fee. The move wasn't charged.",
        payment: "The cancel went through first, so {recipient} wasn't paid and the amount is in your Platform balance, minus its fee. The move wasn't charged.",
      },
      lostToMove: "The earlier move went through first, so the amount is in your Dash wallet. This move wasn't charged.",
      lostToPayment: "The payment went through first, so {recipient} was paid. The move wasn't charged.",
    },
    /** The move is the way out of a move to the Dash wallet too small to cancel: only one of the two goes through. */
    exitMove: {
      line: "This move of {amount} may still go through. Moving again uses the same funds, so only one goes through, and either way the amount, less fees, reaches your Dash wallet.",
      lost: "The earlier move went through first, so the amount is in your Dash wallet. This move wasn't charged.",
    },
    failed: { title: "The move did not go through", text: "Another payment or move from Platform went first, maybe from another device with the same recovery phrase. Anything still on Platform can be moved again." },
    unseen: "Your move has an update.",
    waiting: {
      text: "This transfer is already in progress.",
      held: "An earlier payment or move from Platform may still go through. Wait for it, then move again.",
      sendHeld: "A payment from Platform may still go through. Moving waits until it settles.",
      heldSend: "An earlier payment from Platform may still go through. Wait for it, or open it in Activity and move the funds to your Dash wallet instead; then that payment isn't made.",
      action: "View in Activity",
    },
    check: { loading: "Checking for a pending move…", failed: "Couldn't check for a pending move.", again: "Check again" },
    show: "Show",
    close: "Close",
    /** An `invalid_argument` refusal without a detail. */
    notAccepted: "That was not accepted.",
    error: {
      insufficient: "Not enough on Platform: {needed} needed with the fee, {available} available.",
      insufficientFee: "There is not enough on your Platform addresses to cover the fee.",
      outOfRange: "Dash Platform moves between {min} and {max} at a time.",
      outOfRangeAmount: "Dash Platform does not take a move of this amount.",
      broadcastUnknown: "It may have been sent. Check Activity before trying again.",
      contextUnavailable: "Still syncing. Try again shortly.",
      trustMismatch: "Your Platform addresses could not be verified against the network. Nothing was moved.",
      unavailable: "Dash Platform did not answer. Try again.",
      signerUnavailable: "Unlock the wallet fully and try again.",
      grantExceeded: "The fee went above what you approved. Try again.",
      quoteChanged: "What you can move changed. Review it again.",
      featureOff: "Platform addresses are turned off.",
      /** `code` is the engine's error code. */
      stopped: "It stopped with {code}.",
    },
  },

  /** Dash wallet → Platform (platform/fund.ts). */
  fund: {
    card: {
      stuck: {
        tooSmall: "{amount} is worth less than the Platform fee, so it can't be added.",
        unsupported: "{amount} was locked to add to Platform, and this version can't finish it.",
      },
      finish: "Finish",
      checkAgain: "Check again",
      busy: "Another add to Platform is running.",
    },
    form: {
      intro: "Move Dash to Platform to top up your DashPay username.",
      invalidAmount: "Enter an amount.",
      why: { amount: "Enter an amount first." },
      next: "Continue",
    },
    confirm: {
      quoting: "Working out the fee…",
      quoteFailed: "The fee could not be worked out.",
      rows: {
        from: "From",
        fromValue: "Your Dash wallet",
        to: "To",
        toValue: "Your Platform address",
        fee: "Network fee",
        total: "Total from your wallet",
        platformFee: "Platform fee, taken from the amount",
        receive: "You receive about",
      },
      back: "Back",
      go: "Top Up",
    },
    running: {
      title: "Working…",
      text: "You can close this: Activity shows it.",
    },
    done: {
      applied: { title: "Topped Up", text: "About {amount} was added to your Platform balance." },
      /** `text`: the Add to Platform address result, which has no Check again button: Home's line has it. */
      checking: {
        title: "Checking",
        text: "This may already be on Platform. Home offers Check again.",
      },
      /** `why` is the engine's error code. */
      notApplied: { title: "Not added yet", text: "Not added yet ({why}). Nothing is lost." },
    },
    approvalEnded: {
      pending: "{amount} isn't added yet. Choose Finish: it adds the same Dash, not more.",
      checking: "Choose Check again: it adds no more Dash.",
      unknown: "This didn't finish. If Home shows it pending, finish it there. Otherwise, try again.",
      finish: "Finish",
      checkAgain: "Check again",
    },
    grantInvalid: {
      add: "The approval was not accepted, so nothing was locked. Try again.",
      resume: "Not approved. Your Dash is still waiting: choose Finish again.",
    },
    unseen: "Your add to Platform has an update.",
    show: "Show",
    close: "Close",
    back: "Back",
    error: {
      belowMinimum: "Too small to add: the smallest amount is {amount}.",
      tooSmall: "Too small to add.",
      insufficient: "Not enough Dash in your wallet: {needed} needed with the fee, {available} available.",
      insufficientShort: "Not enough Dash in your wallet.",
      tooManyInputs: "That uses too many coins at once. Try a smaller amount.",
      pending: "An earlier move to Platform is still pending.",
      featureOff: "Platform addresses are not active on this network yet.",
      broadcastUnknown: "The payment may have been sent. Open Tools ▸ Repair to settle it; you can add more once it has.",
      willBeSent: "The payment is still being sent. Try again in a minute.",
      signerUnavailable: "Unlock the wallet fully and try again.",
      contextUnavailable: "Waiting for the network to sync before Platform can be used. Try again shortly.",
    },
  },

  /** Dash wallet ⇄ Shielded and Pay's sends from Shielded (shielded/flow.ts, ShieldedSheet.tsx). */
  shielded: {
    /** A move out of Shielded of several transitions: where the rest goes, on Home's line and in Finish's prompt. */
    move: {
      to: "To {address}",
      /** Home's line for a move that moved part of its amount: what is still in Shielded. */
      left: "{left} still in Shielded",
    },
    /** While Shielded's account is not established (shielded/syncing.ts). */
    sync: {
      syncing: "Shielded is still syncing. Try again when it finishes.",
      /** Instead of `syncing` when the vault's lock (`locked`, `mixingOnly`) or a watch-only wallet holds
       * the viewing key's first bind. */
      locked: "Unlock the wallet to sync Shielded, then try again.",
      mixingOnly: "Unlock the wallet fully to sync Shielded, then try again.",
      watchOnly: "Shielded isn't available in a watch-only wallet.",
      /** Receive's line while the first scan runs; `percent` is formatted. */
      progress: "Syncing Shielded… {percent}",
      scanning: "Scanning…",
      /** `when` is how long ago, as "5 min ago". */
      lastChecked: "Last checked {when}",
    },
    /** Where this version cannot send from Shielded (shielded/spends.ts). `source`: a "Pay from" row. */
    spends: {
      unavailable: "Sending from Shielded isn't available in this version yet. Your Shielded balance is safe.",
      source: "Not available in this version",
    },
    /** Where a move into Shielded would be, while this version cannot send from Shielded (shielded/spends.ts). */
    shieldInUnavailable: "Moving into Shielded isn't available in this version yet.",
    /** Receive's Shielded tab, in place of the address, while this version cannot send from Shielded. */
    receiveUnavailable: "Shielded addresses aren't available in this version yet. Payments to one you gave out earlier still arrive.",
    card: {
      inactive: "Shielded is not active on this network yet.",
      finish: "Finish",
      checkAgain: "Check again",
      /** `refreshing`: the last move's change is not spendable until the Shielded balance refreshes. */
      why: { empty: "Nothing in Shielded to send yet.", busy: "Another Shielded move is running.", refreshing: "Waiting for the Shielded balance to refresh after your last move." },
    },
    /** What payments that may still go through hold of the Shielded balance (not in it). `amount`
     * is the held total with its unit; `count` the payments holding it. */
    held: {
      one: "{amount} is held for a payment that may still go through. If the network shows it can no longer go through, the amount comes back to your Shielded balance. DashPay Desktop keeps checking while it's open.",
      other: "{amount} is held for {count} payments that may still go through. If the network shows one can no longer go through, its part comes back to your Shielded balance. DashPay Desktop keeps checking while it's open.",
    },
    titles: { add: "Shield" },
    /** Transfer's route lines. */
    form: {
      add: "Move Dash into Shielded to pay privately.",
      out: "Move Shielded funds to your Dash wallet's next receive address.",
      toPlatform: "Move Shielded funds to your Platform address.",
    },
    confirm: {
      quoting: "Working out the fee…",
      quoteFailed: "The fee could not be worked out.",
      /** Max from the Dash wallet: `total` is everything the lock spends, `fee` its network fee, `poolFee` the Platform
       * pool fee and `receive` what Shielded gets. */
      fee: "Network fee",
      coreFee: "Core network fee",
      poolFee: "Platform pool fee, taken from the amount",
      total: "Total",
      totalFromWallet: "Total from your wallet",
      gain: "Added to Shielded",
      receive: "You receive about",
      to: "To",
      memo: "Memo",
      slow: "This takes up to a minute. Keep DashPay Desktop open.",
      /** A move of more steps than fit in a minute: about how many minutes they take, one after another. */
      slowSteps: { one: "This takes about a minute. Keep DashPay Desktop open.", other: "This takes about {count} minutes. Keep DashPay Desktop open." },
      slowFirst: "The first Shielded payment takes a little longer.",
      back: "Back",
      go: "Confirm",
      shield: "Shield",
      unshield: "Unshield",
    },
    running: {
      title: "Working…",
      prove: "This takes up to a minute. You can close this: Activity shows it.",
      lock: "Locking the Dash and waiting for the network. You can close this: Activity shows it.",
    },
    progress: {
      label: "Transfer steps",
      stage: {
        checkTransfer: "Checking the transfer",
        coreAssetLock: "Locking Dash and obtaining the Core proof",
        confirmCoreLock: "Confirming the Core asset lock",
        shieldedProof: "Building the Shielded proof",
        buildPlatformWithdrawal: "Building the withdrawal",
        platformSubmission: "Submitting to Dash Platform for confirmation",
        confirmPlatformWithdrawal: "Verifying the Platform withdrawal",
        creditPlatform: "Updating the Platform balance",
        refreshShielded: "Refreshing the Shielded balance",
      },
      state: {
        done: "Complete",
        current: "In progress",
        upcoming: "Upcoming",
        waiting: "Waiting for confirmation",
        failed: "Failed",
      },
      errorCode: "It stopped with {code}.",
      balanceUnavailable: "The transfer was confirmed. Your updated Shielded balance is unavailable.",
      checkActivity: "Check Activity for the result of your transfer.",
    },
    done: {
      add: { title: "Shielded", text: "Your Shielded balance on Home updates after sync." },
      backgroundRefresh: "Your Shielded balance is refreshing.",
      /** A move to Shielded on its way. */
      waiting: { title: "Pending", text: "It shows as pending on Home until it lands." },
      /** `text`: the Shielded and CoinJoin move results, which have no Check again button: Home's line has it. */
      checking: {
        title: "Checking",
        text: "This may already be in Shielded. Home offers Check again.",
      },
      /** `why` is the engine's error code. */
      notApplied: { title: "Not added yet", text: "Not added yet ({why}). Nothing is lost." },
      send: { title: "Sent", text: "{amount} was sent privately." },
      /** Generic pending Shielded spend toast: neither renderer nor engine blocks a repeat spend while a recorded one is unresolved. */
      pendingToast: {
        sent: "Sent. Don't send it again: Activity shows it until it's confirmed.",
        sending: "Sending… Don't send it again: Activity shows it until it's confirmed.",
      },
      poolTooSmall: {
        title: "Shielded pool too small",
        text: "Not enough people use Shielded yet for this. The amount returns to Shielded once it's safe. Don't send it again until it's back.",
      },
      out: { title: "On its way", text: "About {amount} will arrive in your Dash wallet." },
      toPlatform: { title: "Unshielded", text: "Moved to your Platform address {addr}." },
    },
    unrecorded: {
      title: "An earlier payment may still go through",
      text: "A shielded payment from before the restart may still go through, and the wallet no longer has its record. If you go on, you may pay twice.",
      go: { send: "Send anyway", out: "Move anyway" },
      back: "Go back",
      refused: "A shielded payment from before the restart may still go through. Confirm to send anyway.",
    },
    fundingUnknown: "This may have been sent. Open Tools ▸ Repair to settle it before moving into Shielded again.",
    /** `platform.will_be_sent` with a recorded step artifact (or an unknown/missing artifact): Tools ▸ Repair lists this step. */
    fundingWillBeSent: "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop, then open Tools ▸ Repair.",
    /** `platform.will_be_sent` with a txid artifact (an unresumed lock row, e.g. from a restore): Tools ▸ Repair has no record for it. */
    fundingWillBeSentRow: "An earlier transfer from your Dash wallet is still being sent. Wait a few minutes and try again. If it still stops here, restart DashPay Desktop.",
    close: "Close",
    show: "Show",
    unseen: "Your Shielded move has an update.",
    /** Pay's send from Shielded waits until the last Transfer move's result is seen. */
    unseenSend: "Your last Shielded move has an update. Open it before you send from Shielded again.",
    receive: {
      copy: "Copy address",
      loading: "Getting your Shielded address…",
      /** Under the address while Shielded's first scan runs. */
      early: "You can receive now. Your Shielded balance shows when the sync finishes.",
      locked: "Unlock the wallet to show your Shielded address.",
      mixingOnly: "Unlock the wallet fully to show your Shielded address.",
      unlock: "Unlock",
      watchOnly: "Shielded isn't available in a watch-only wallet.",
      qr: "QR code of {address}",
    },
    /** Home's notice while the Shielded store stays closed (`shielded.store_closed`), by the engine's
     * reason (MG). Report a problem is `settings.about.links.issues`, with its hint. */
    closed: {
      title: "Shielded couldn't open",
      inUse: "Shielded is in use by another copy of DashPay Desktop. Close it, then restart. The rest of your wallet works as usual.",
      "inUse@mobile":
        "Shielded is still in use. Close DashPay Desktop and open it again. The rest of your wallet works as usual.",
      failed: "Shielded couldn't be opened. Restart to try again; if it still doesn't open, choose Report a problem, and keep your wallet data as it is. The rest of your wallet works as usual.",
      "failed@mobile":
        "Shielded couldn't be opened. Close DashPay Desktop and open it again to try once more; if it still doesn't open, choose Report a problem, and don't remove the app. The rest of your wallet works as usual.",
      damaged: "Shielded couldn't be opened. Choose Report a problem, and keep your wallet data as it is. The rest of your wallet works as usual.",
      noUpgradeCopy: "Shielded couldn't be opened after the update. Choose Report a problem, and keep your wallet data as it is. The rest of your wallet works as usual.",
      restart: "Restart",
      "restart@mobile": "Close DashPay Desktop",
    },
    error: {
      poolTooSmall: "Not enough people use Shielded yet for this. Try again later.",
      spendRefused: "The Shielded payment was refused.",
      invalidAddress: "Enter a Shielded address of this network.",
      insufficient: "Not enough in Shielded: {needed} needed with the fee, {available} available.",
      insufficientShort: "Not enough in Shielded.",
      fundingInsufficient: "Not enough Dash in your wallet: {needed} needed with the fee, {available} available.",
      fundingInsufficientShort: "Not enough Dash in your wallet.",
      largerAmount: "Enter a larger amount.",
      belowMinimumAdd: "Too small to add: the smallest amount is {amount}.",
      belowMinimum: "Too small: the smallest amount is {amount}.",
      tooManyInputs: "That uses too many coins at once. Try a smaller amount.",
      tooManyNotes: "That's too many Shielded amounts for one move. Move up to {amount} first, then the rest.",
      tooManyNotesShort: "That takes too many separate Shielded amounts for one move. Try a smaller amount.",
      moveUpTo: "Move up to {amount}.",
      movedPart: "{moved} moved. {left} is still in Shielded.",
      movedOnly: "{moved} moved.",
      unreadable: "Another version of this app started a move out of Shielded. This version won't finish it.",
      pending: "An earlier move into Shielded is still pending.",
      contextUnavailable: "Waiting for the network to sync before Shielded can be used. Try again shortly.",
      trustMismatch: "Your Shielded account could not be verified against the network. Nothing was moved.",
      featureOff: "Shielded is turned off.",
      toPlatformUnknown: "This move may still go through. Don't move these Shielded funds again until Activity shows it done or failed.",
    },
  },
} as const satisfies Tree;
