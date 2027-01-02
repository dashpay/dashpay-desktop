// What the app says for whatever a call may throw. The engine's `message` is English for the log and never shown:
// the sentence comes from the error's code, in the app's language (catalog/errors.ts, else `onboarding.failure`).
import { t, type Key } from "../i18n";
import { en } from "../i18n/en";
import { flatten } from "../i18n/core";
import { type Chain, masked, unitName } from "../format/amount";
import type { Display } from "../format/display";
import { isAppError } from "./backend";
import type { ErrorCode } from "./generated/types";

/** Stands for the open payments from the Shielded balance where their records can't be read (`AbandonedPayment.unread`). */
export const UNREAD_PAYMENTS = "0".repeat(64);

/** An error the app raises itself, `message` its own words in the user's language: shown as it is. */
export class Said extends Error {}

type Known = Key & (`errors.${string}` | `pay.error.${string}` | "masternodes.shared.error.mainnet_send_off" | "dashpay.sign.err.feeTooHigh" | "dashpay.failure.registeredElsewhereMissing" | `dashpay.registration.startError.${string}` | "dashpay.registration.availability.voteClosed" | `pay.earlier.${string}` | `pay.finish.${string}` | `tools.psbt.errors.${string}`);

/** Codes that say what another code says, and those with nothing for a person to act on (`null`: the general
 * sentence, with the code). Every other code has a text of its own; errorWords.test.ts holds the list whole. */
export const SAME_AS: Partial<Record<ErrorCode, Known | null>> = {
  // The app's own mistakes, tests and developer builds.
  "app.not_selftest": null,
  "app.not_developer_build": null,
  "app.selftest": null,
  "app.selftest_passphrase_file": null,
  "app.unknown_handle": null,
  "app.too_many_handles": null,
  "app.screen_protection": null,
  "app.device_unsupported": "errors.notAvailable",
  "app.explorer_open": "errors.app.browser_open",
  "app.backup_folder_missing": "errors.app.folder_open",
  "app.update_check": "errors.app.update",
  "app.update_not_published": "errors.app.update",
  "app.update_download": "errors.app.update",
  "app.update_signature": "errors.app.update",
  "app.update_install": "errors.app.update",
  "app.update_state": "errors.app.update",
  "app.update_busy": "errors.app.updateBusy",
  "app.transfer_preparing": "errors.app.updateBusy",
  "app.shared_send_off": "masternodes.shared.error.mainnet_send_off",
  "app.shared_send_unsupported": "errors.notAvailable",
  "coinjoin.restored": "errors.restored",
  "coinjoin.watch_only": "errors.watchOnly",
  "coinjoin.insufficient_funds": "errors.notEnough",
  "coinjoin.vault_locked": "errors.unlockFully",
  "coinjoin.grant_invalid": "errors.authorizationExpired",
  "coinjoin.spv_not_running": "errors.spv_not_running",
  "coinjoin.no_peers": "errors.noPeers",
  "coinjoin.broadcast_rejected": "errors.rejected",
  "coinjoin.mixing_active": "errors.mixing",
  "coinjoin.move_running": "errors.moveRunning",
  "coinjoin.plan_changed": "errors.changed",
  "connect.protocol": "errors.platformOff",
  "connect.plan_changed": "errors.changed",
  "console.parse_error": null,
  "console.rpc_error": null,
  "console.not_available": "errors.notAvailable",
  "console.authorization_required": "errors.unlockFully",
  "console.wallet_required": "errors.network_not_open",
  "credits.funding_insufficient": "errors.notEnough",
  "credits.below_minimum": "errors.tooSmall",
  "credits.coins_locked": "errors.coinsLocked",
  "credits.withdrawal_out_of_range": "errors.credits.out_of_range",
  "credits.send_out_of_range": "errors.credits.out_of_range",
  "credits.quote_changed": "errors.changed",
  "credits.too_many_inputs": "errors.tooManyInputs",
  "credits.coins_changed": "errors.changed",
  "credits.mixing_active": "errors.mixing",
  "credits.move_running": "errors.moveRunning",
  invalid_config: null,
  // Accounts under a wallet: no screen asks for one yet.
  no_accounts: null,
  empty_accounts: null,
  accounts_not_synced: null,
  account_limit: null,
  accounts_changed: null,
  account_unfinished: null,
  account_closed: null,
  // `detailText` says it better where it can.
  invalid_argument: "errors.notAccepted",
  wallet: null,
  sdk: null,
  no_peers: "errors.noPeers",
  invalid_query: null,
  stale_cursor: null,
  internal: null,
  restored: "errors.restored",
  "governance.no_peers": "errors.noPeers",
  "governance.list_unavailable": "errors.masternodes.list_unavailable",
  "governance.not_implemented": "errors.notAvailable",
  "labels.invalid_address": "errors.invalid_address",
  "masternode.watch_only": "errors.watchOnly",
  "masternode.vault_locked": "errors.unlockFully",
  "masternode.grant_invalid": "errors.authorizationExpired",
  "platform.proof_invalid": "errors.platform.unverified",
  "platform.sync_not_ready": "errors.spv_not_running",
  "platform.trust_mismatch": "errors.platform.unverified",
  "platform.signer_unavailable": "errors.unlockFully",
  "platform.grant_invalid": "errors.authorizationExpired",
  "platform.grant_exceeded": "errors.aboveApproved",
  "platform.broadcast_unknown": "errors.mayBeSent",
  "platform.restored": "errors.restored",
  "platform.needs_grant": "errors.unlockFully",
  "platform.lease_revoked": "errors.platform.locked",
  "platform.lease_expired": "errors.platform.locked",
  "platform.feature_off": "errors.platformOff",
  "platform.not_implemented": "errors.notAvailable",
  "psbt.too_large": "errors.app.file_too_large",
  "psbt.fee_rate_too_high": "errors.psbt.absurd_fee",
  "psbt.coin_held": "tools.psbt.errors.coinHeld",
  "psbt.coin_spent": "tools.psbt.errors.coinSpent",
  "psbt.coin_in_use": "tools.psbt.errors.coinInUse",
  "psbt.coin_in_use_no_abandon": "tools.psbt.errors.coinInUseNoAbandon",
  "psbt.watch_only": "errors.watchOnly",
  "psbt.grant_exceeded": "errors.aboveApproved",
  "psbt.no_peers": "errors.noPeers",
  "psbt.broadcast_rejected": "errors.rejected",
  "psbt.broadcast_unknown": "errors.mayBeSent",
  "rates.invalid_currency": null,
  "registration.funding_insufficient": "errors.notEnough",
  "registration.coins_locked": "errors.coinsLocked",
  "registration.coins_changed": "errors.changed",
  "registration.not_synced": "errors.stillSyncing",
  "registration.quote_changed": "errors.changed",
  "registration.refunded": "errors.registration.payment_consumed",
  "registration.identity_found": "dashpay.registration.startError.identityFound",
  "registration.identity_out_of_reach": "dashpay.registration.startError.identityOutOfReach",
  "registration.identity_unchecked": "dashpay.registration.startError.identityUnchecked",
  "registration.registered_elsewhere": "dashpay.failure.registeredElsewhereMissing",
  "name.contest_open": "dashpay.registration.availability.voteClosed",
  "send.invalid_address": "errors.invalid_address",
  "send.dust_amount": "errors.tooSmall",
  "send.amount_exceeds_balance": "errors.notEnough",
  "send.amount_with_fee_exceeds_balance": "errors.notEnough",
  "send.amount_too_small_after_fee": "errors.tooSmall",
  "send.absurd_fee": "errors.psbt.absurd_fee",
  "send.watch_only": "errors.watchOnly",
  "send.restored": "errors.restored",
  "send.vault_locked": "errors.unlockFully",
  "send.grant_invalid": "errors.authorizationExpired",
  "send.grant_exceeded": "errors.aboveApproved",
  "send.no_peers": "errors.noPeers",
  "send.broadcast_rejected": "errors.rejected",
  "send.broadcast_unknown": "errors.mayBeSent",
  "send.cancelled": "errors.platform.cancelled",
  "shielded.funding_insufficient": "errors.notEnough",
  "shielded.below_minimum": "errors.tooSmall",
  "shielded.coins_locked": "errors.coinsLocked",
  "shielded.too_many_inputs": "errors.tooManyInputs",
  "shielded.tip_pending": "errors.shielded.spend_pending",
  "shielded.mixing_active": "errors.mixing",
  "shielded.nothing_to_move": "errors.coinjoin.nothing_to_move",
  "shielded.move_running": "errors.moveRunning",
  "shielded.coins_changed": "errors.changed",
  "shielded.earlier_open": "pay.earlier.reviewAgain",
  "shielded.earlier_unconfirmed": "pay.earlier.unconfirmedAgain",
  "shielded.earlier_arrived": "pay.earlier.arrivedAfterAll",
  "shielded.earlier_unchecked": "pay.earlier.unchecked",
  "shielded.paid_since": "pay.finish.unread",
  "shielded.paid_since_unread": "pay.finish.unread",
  "sign.fee_too_high": "dashpay.sign.err.feeTooHigh",
  "sign.network": "errors.connect.network",
  "sign.unsupported": "errors.connect.unsupported",
  "sign.invalid": "errors.connect.invalid",
  "sign.stale": "errors.connect.stale",
  "sign.unknown_identity": "errors.connect.hint",
  "sign.answered": "errors.connect.answered",
  "sign.credits": "errors.connect.credits",
  "sign.broadcast_failed": "errors.platform.unavailable",
  "sign.outcome_unknown": "errors.mayBeSent",
  "signer.locked": "errors.unlockFully",
  "signer.path_not_allowed": null,
  "signer.key_mismatch": null,
  "signer.decrypt_failed": null,
  "signer.no_secret": "errors.watchOnly",
  "signer.derivation_failed": null,
  "vault.grant_purpose_mismatch": "errors.authorizationExpired",
  "vault.attestation_unsupported": "errors.vault.attestation",
  "vault.attestation_failed": "errors.vault.attestation",
  "masternodes.not_implemented": "errors.notAvailable",
  "masternodes.shared_stage": "errors.changed",
};

const keys = new Set(flatten(en).keys());

/** The key of `code`'s sentence, `null` for the general one. Texts of its own first, then the ones setup shares. */
export function errorKey(code: ErrorCode): Key | null {
  const same = SAME_AS[code];
  if (same !== undefined) return same;
  for (const key of [`errors.${code}`, `masternodes.myMasternodes.errors.${code.replace(/^masternodes\./, "")}`, `onboarding.failure.${code}`]) if (keys.has(key)) return key as Key;
  return null;
}

export type FundingDisplay = Pick<Display, "chain" | "masked">;

export function fundingMask(discreet: boolean, display?: FundingDisplay): string | undefined {
  return discreet ? display?.masked() ?? masked() : undefined;
}

export function fundingSetAside(chain: Chain = "main"): string {
  return t("errors.fundingSetAside", { unit: unitName("DASH", chain) });
}

type HeldReason = keyof typeof en.errors.fundingHeld;

export function heldText(held: number | null | undefined, heldReason: string | null | undefined, amount: (duffs: number) => string, mask?: string): string | null {
  if (held == null || held <= 0 || !heldReason || !Object.hasOwn(en.errors.fundingHeld, heldReason)) return null;
  return t(`errors.fundingHeld.${heldReason as HeldReason}`, { amount: mask ?? amount(held) });
}

export function heldFundingText(e: unknown, amount: (duffs: number) => string, mask?: string): string | null {
  if (!isAppError(e) || e.data?.kind !== "duffs") return null;
  return heldText(e.data.held, e.data.heldReason, amount, mask);
}

/** The engine's own English a person can act on, and what the app says for it: `invalid_argument` carries every such
 * refusal, so its code alone tells nothing. A named group is the text's placeholder. errorWords.test.ts holds the list to
 * rust/crates both ways: a phrase the engine dropped, and a sentence of its gift cards or swaps nobody listed.
 *
 * A phrase is known only at the start of a message (`detail`), so nothing an address, a page or a node adds after the
 * engine's own words is read as one. The same test lists the messages that don't start with words of the engine. */
export const DETAILS: readonly [RegExp, Known | "dex.address.enter" | "dex.sell.maxAboveMaximum"][] = [
  // What was already sent comes first.
  [/A payment was already started for this|The recorded transaction ID is invalid|Check the gift card order in Spend & buy before paying it again/, "pay.error.orderStarted"],
  [/This swap was already sent\. Its deposit address must not be paid again/, "pay.error.swapSent"],
  [/\S+ asks for far more DASH than this card is worth/, "pay.error.farOver"],
  [/This payment has to arrive within minutes\. Choose coins that are not waiting/, "pay.error.waitsForIncoming"],
  [/CardsRelay changed this card's price/, "errors.platform.price_changed"],
  [/this payment would use (more than )?\d+ coins and at most \d+ can be used: send Dash to your own wallet first to combine them/, "errors.detail.combineFirst"],
  [/the words do not match the phrase/, "errors.detail.phraseMismatch"],
  [/looks like a secret key, not a public key/, "errors.detail.secretKey"],
  [/not an operator BLS public key/, "errors.detail.operatorKey"],
  [/not a platform node id/, "errors.detail.nodeId"],
  [/an owner-key withdrawal pays the payout address: it takes no destination/, "errors.detail.ownerPays"],
  [/the voting key is not a P2PKH address/, "errors.detail.votingKey"],
  [/not a ProTx hash or a service address/, "errors.detail.proTx"],
  [/not a WIF or 64-hex private key/, "errors.detail.privateKey"],
  [/an uncompressed WIF is not accepted/, "errors.detail.privateKey"],
  [/the key is for \w+, not this network/, "errors.detail.keyNetwork"],
  [/the wallet holds only mixed coins here/, "errors.detail.onlyMixed"],
  [/the wallet holds no coin to spend to itself/, "errors.detail.noCoin"],
  [/not a username|invalid username/, "errors.detail.notUsername"],
  [/not an identity id or a username/, "errors.detail.notUsername"],
  [/not a payment, contact or invitation link/, "errors.detail.notLink"],
  [/the contact's address went to another payment; pay again/, "errors.detail.addressTaken"],
  [/receive address changed|username changed owner/, "errors.detail.receiveChanged"],
  [/the amount is above Platform's largest/, "errors.detail.aboveLargest"],
  [/another rescan is running/, "errors.detail.rescanRunning"],
  [/not an e-mail address/, "errors.giftCards.email"],
  [/the wallet only watches this identity/, "errors.detail.watchedIdentity"],
  [/amount \d+ is above the maximum supply/, "errors.detail.supply"],
  [/this network has no block explorer/, "errors.detail.noExplorer"],
  [/a note is at most/, "errors.detail.noteTooLong"],
  [/a masternode label has at most/, "errors.detail.labelTooLong"],
  [/one import takes at most/, "errors.detail.tooManyKeys"],
  [/no key to import/, "errors.detail.noKeys"],
  [/on mainnet and testnet, .+ are set by launch flags only/, "errors.detail.flagsOnly"],
  [/The faucet gives test Dash on testnet only/, "errors.detail.faucet"],
  // Explore's directory.
  [/No such place in the directory|The directory lists no such detail/, "errors.explore.gone"],
  [/The directory download was not agreed to|The merchant directory is not downloaded/, "errors.explore.download"],
  [/The merchant directory could not be read|Could not start the directory's network client/, "errors.explore.unreadable"],
  [/the app was not disconnected, because the change could not be saved|could not remove saved WalletConnect state/, "errors.walletconnect.notDisconnected"],
  [/the saved sessions of the wallet that approved this app could not be read yet; try again/, "errors.walletconnect.notReadYet"],
  [/WalletConnect is not (available right now|configured)/, "errors.walletconnect.unavailable"],
  [/WalletConnect is available on mainnet and testnet only/, "errors.walletconnect.mainnetAndTestnet"],
  [/Enable experimental WalletConnect/, "errors.walletconnect.enableFirst"],
  [/Unlock the wallet to use WalletConnect/, "errors.walletconnect.unlock"],
  [/This wallet is watch-only\. Add its file, keys or recovery phrase to connect it to apps/, "errors.walletconnect.watchOnly"],
  [/Session has no approved wallet/, "errors.walletconnect.reconnect"],
  // Swaps.
  [/Could not reach NEAR Intents to check swap status|Could not read NEAR Intents status|Unexpected status payload/, "errors.swap.statusUnread"],
  [/The swap deposit pays more fee than expected|The swap route changed while|The quote (does not guarantee|has no valid DASH deposit|requires an unsupported DASH deposit)/, "errors.swap.changed"],
  [/This quote (may pay much less than it shows|asks for far more DASH than the amount is worth)/, "errors.swap.poorQuote"],
  [/This swap quote has expired/, "errors.swap.expired"],
  [/No swap route is currently available/, "errors.swap.noRoute"],
  [/The amount is below the (?:Maya )?swap minimum/, "errors.swap.belowMinimum"],
  [/Selected swap asset is not available|Buying Dash with this asset is not supported|This asset is not routable/, "errors.swap.assetOff"],
  [/DASH is temporarily unavailable on NEAR Intents/, "errors.swap.dashOff"],
  [/Fixed receive amounts require|A fixed receive amount requires/, "errors.swap.dashAmount"],
  [/Dash DEX is available on Mainnet only/, "errors.swap.mainnetOnly"],
  [/Could not load swap markets/, "errors.swap.markets"],
  [/Enter a refund address|A refund address is required/, "errors.swap.refundNeeded"],
  [/Enter a destination address/, "errors.swap.destinationNeeded"],
  [/Enter (a positive amount|a valid numeric amount|an amount greater than zero)/, "errors.swap.amountNeeded"],
  [/Too many decimal places for the receive asset/, "errors.swap.decimals"],
  [/Amount is too large/, "errors.swap.amountTooLarge"],
  [/Swap order not found/, "errors.swap.gone"],
  // Raised on a retry whose quote is forgotten: the deposit may have gone.
  [/This draft is not a swap deposit/, "errors.mayBeSent"],
  [/Could not open the swap explorer link/, "errors.swap.explorer"],
  [/(?<provider>NEAR Intents) did not return a deposit address/, "errors.provider.unreadable"],
  [/The swap deposit differs from the reviewed quote|This swap quote changed/, "errors.swap.changed"],
  [/The minimum for this swap is (?<amount>[\d.]+) (?<symbol>\S+)\./, "errors.swap.minimum"],
  [/The maximum for this swap is (?<amount>[\d.]+ \S+)\./, "dex.sell.maxAboveMaximum"],
  [/NEAR Intents can't quote this swap right now/, "errors.swap.noQuote"],
  [/No quote for this XRP address/, "errors.swap.xrpTag"],
  [/Swaps can't send to an exchange's Stellar address/, "errors.swap.exchange"],
  [/This Stellar address can't receive (?<symbol>\S+) yet/, "errors.swap.trustline"],
  [/That refund address isn't a valid (?<chain>.+) address\. Check/, "errors.swap.refundAddress"],
  [/That destination address isn't a valid (?<chain>.+) address\. Check/, "errors.swap.destinationAddress"],
  [/That looks like a Dash address\. Enter a (?<chain>.+) address instead/, "errors.swap.dashAddress"],
  [/That looks like an EVM \(0x…\) address, not a (?<chain>.+) address/, "errors.swap.evmAddress"],
  [/That (?<chain>.+) address has a typo/, "errors.swap.addressTypo"],
  [/Enter a valid (?<chain>.+) \(0x…\) address/, "errors.swap.enterAddress"],
  [/That doesn't look like a valid (?<chain>.+) address/, "errors.swap.enterAddress"],
  [/Enter an address\./, "dex.address.enter"],
  [/Could not read or save Dash DEX orders/, "errors.swap.notSaved"],
  [/(Bitrefill did not confirm payment instructions for this order|The Bitrefill invoice changed)\. Create a new order before paying/, "errors.giftCards.invoiceReplaced"],
  [/The gift card quote expired/, "errors.giftCards.quoteExpired"],
  [/PiggyCards returned an order that already exists/, "errors.giftCards.orderExists"],
  [/(Finish or cancel the active payment before|A payment was recorded for this gift card order|CardsRelay (received a payment for|still accepts a late payment for|updated|reports a status this wallet doesn't know for) this order)/, "errors.giftCards.keepOrder"],
  [/(CardsRelay changed this order's refund address|The (CTX|CardsRelay|gift card) invoice changed)\. Get a new quote before paying|The provider did not return a valid DASH payment invoice|The payment differs from the gift card invoice/, "errors.giftCards.invoiceReplaced"],
  [/((CTX|CardsRelay) has not returned a payable invoice\. )?Refresh the .+ before paying|Refresh the gift card quote and confirm/, "errors.giftCards.refreshFirst"],
  [/This order belongs to the CardsRelay account (?<account>.+)\. Sign in with it/, "errors.giftCards.otherAccount"],
  [/This Bitrefill gift card is not ready to redeem yet|(CTX|PiggyCards) has not completed this gift card/, "errors.giftCards.notReady"],
  [/The redemption link changed or is unavailable|Could not open the (Bitrefill|gift card) redemption link/, "errors.giftCards.redeemPage"],
  [/No payment was recorded for this order/, "errors.giftCards.noPayment"],
  [/Could not open the PiggyCards terms/, "errors.app.browser_open"],
  [/The wallet network changed|This draft belongs to a different payment flow/, "errors.changed"],
  // Gift cards: the companies' refusals, then what any of them says.
  [/(?<provider>CTX|Bitrefill|PiggyCards|CardsRelay) refused access|Your (?<other>Bitrefill) session expired/, "errors.provider.signIn"],
  [/Sign in to (?<provider>PiggyCards|CardsRelay|CTX) first/, "errors.provider.signInFirst"],
  [/(?<provider>Bitrefill) sign-in was cancelled/, "errors.provider.signInCancelled"],
  [/(?<provider>Bitrefill) sign-in timed out/, "errors.provider.signInTimedOut"],
  [/(?<provider>Bitrefill) (could not complete sign-in|did not return an? (authorization code|access token|client identifier)|returned an (invalid sign-in redirect|unexpected sign-in issuer)|sign-in request failed)/, "errors.provider.signInFailed"],
  [/Could not receive (?<provider>Bitrefill) sign-in response/, "errors.provider.signInFailed"],
  [/(?<provider>PiggyCards) (did not return a user ID|returned an invalid sign-in response)/, "errors.provider.signInFailed"],
  [/Could not sign out of (?<provider>Bitrefill)/, "errors.provider.signOutFailed"],
  [/Sign out of (?<provider>PiggyCards) before/, "errors.provider.signOutFirst"],
  [/Set up a (?<provider>PiggyCards) account first/, "errors.provider.setUpFirst"],
  [/Accept the (?<provider>PiggyCards) terms/, "errors.provider.acceptTerms"],
  [/Verify your (?<provider>PiggyCards) email/, "errors.provider.verifyEmail"],
  [/(?<provider>Bitrefill) requires account verification/, "errors.provider.verifyAccount"],
  [/Enter the code from your (?<provider>PiggyCards) email/, "errors.provider.enterCode"],
  [/(?<provider>Bitrefill|PiggyCards) (gift cards|purchases) are available on mainnet only/, "errors.provider.mainnetOnly"],
  [/(?<provider>CardsRelay) gift cards work on mainnet and testnet only/, "errors.provider.mainnetAndTestnet"],
  [/(?<provider>PiggyCards) gift cards are not available in your region/, "errors.provider.region"],
  [/(Enable experimental|Turn on) (?<provider>Bitrefill|CTX|PiggyCards|CardsRelay) gift cards/, "errors.provider.enableFirst"],
  [/(?<provider>CardsRelay) can't take Dash payments|Dash payment is currently unavailable for this (?<other>Bitrefill) card/, "errors.provider.noDash"],
  [/Unlock the wallet to use( Bitrefill| CTX| CardsRelay)? gift cards/, "errors.giftCards.unlock"],
  [/Request an email code first/, "errors.giftCards.requestCode"],
  [/That code is not right\. (?<count>\d+) \S+ left/, "errors.giftCards.codeWrongLeft"],
  [/That code is not right/, "errors.giftCards.codeWrong"],
  [/That code expired/, "errors.giftCards.codeExpired"],
  [/Too many wrong codes/, "errors.giftCards.codeTries"],
  [/Enter the 6-digit code/, "errors.giftCards.enterCode"],
  [/Enter a valid email address/, "errors.giftCards.email"],
  [/The amount is below this card's minimum of (?<amount>[$£€]?[\d.]*\d)/, "errors.giftCards.minimumOf"],
  [/The amount is above this card's maximum of (?<amount>[$£€]?[\d.]*\d)/, "errors.giftCards.maximumOf"],
  [/The amount is below this card's minimum/, "errors.giftCards.minimum"],
  [/The amount is above this card's maximum/, "errors.giftCards.maximum"],
  [/This merchant doesn't sell that amount|Choose an available gift card amount|This gift card value is unavailable/, "errors.giftCards.otherAmount"],
  [/PiggyCards does not have that many of this card/, "errors.giftCards.fewerLeft"],
  [/PiggyCards sells up to (?<amount>\$[\d,]+) in one order/, "errors.giftCards.orderLimit"],
  [/This card is sold out|This Bitrefill gift card is currently out of stock/, "errors.giftCards.soldOut"],
  [/The daily CardsRelay spending limit/, "errors.giftCards.dailyLimit"],
  [/Bitrefill guest purchase limit reached/, "errors.giftCards.guestLimit"],
  [/This (CardsRelay|CTX) merchant is currently unavailable|CTX merchant details are unavailable/, "errors.giftCards.merchantOff"],
  [/CardsRelay refused this wallet's refund address/, "errors.giftCards.refundAddress"],
  [/This .+ order is no longer awaiting payment/, "errors.giftCards.orderClosed"],
  [/This order is being deleted|This .*order is unavailable|The PiggyCards account of this order is unavailable|CardsRelay has no such order/, "errors.giftCards.orderGone"],
  [/CardsRelay is still creating the order/, "errors.giftCards.orderPending"],
  [/CTX has not returned a payable invoice/, "errors.giftCards.invoiceNotReady"],
  [/The .+ invoice is unavailable/, "errors.giftCards.invoiceExpired"],
  [/CTX changed this order's payment request/, "errors.giftCards.invoiceChanged"],
  [/CardsRelay changed this card's currency/, "errors.giftCards.currencyChanged"],
  [/(CTX|PiggyCards|CardsRelay) changed this order's price/, "errors.giftCards.priceChanged"],
  [/Enter an email address for your Bitrefill receipt|Sign in with Bitrefill or check out as guest with a receipt email/, "errors.giftCards.receiptEmail"],
  [/Choose a valid 2-letter country code/, "errors.giftCards.country"],
  [/Choose a valid gift card amount/, "errors.giftCards.amount"],
  [/This Bitrefill gift card is not currently available for Dash payment/, "errors.giftCards.noDash"],
  [/Choose a wallet that can send DASH/, "errors.giftCards.wallet"],
  [/This wallet is no longer available/, "errors.network_not_open"],
  [/Could not (open|determine) local sign-in|Could not open Bitrefill sign-in/, "errors.giftCards.browser"],
  [/Could not (read or save the gift card orders|(read|save|delete)( the)? (CTX|CardsRelay))/, "errors.giftCards.notSaved"],
  [/Can't reach (?<provider>CTX)\. Nothing was paid/, "errors.provider.unreachableUnpaid"],
  [/(Could not (reach|start the)|Lost connection to) (?<provider>Maya Protocol|NEAR Intents|CTX|Bitrefill|PiggyCards|CardsRelay)/, "errors.provider.unreachable"],
  [/(?<provider>Bitrefill|CardsRelay|NEAR Intents) is busy/, "errors.provider.busy"],
  [/(?<provider>CardsRelay|NEAR Intents|Maya Protocol) is unavailable right now/, "errors.provider.unavailable"],
  [/(?<provider>Maya Protocol|NEAR Intents|Bitrefill|PiggyCards|CardsRelay|CTX) (declined|refused|rejected|request failed|could not (complete|sign in))/, "errors.provider.declined"],
  [/Unexpected response format from (?<provider>Maya Protocol|NEAR Intents)/, "errors.provider.unreadable"],
  [/(?<provider>Bitrefill|PiggyCards|CardsRelay|CTX) (returned|did not return)/, "errors.provider.unreadable"],
];

/** Which of DETAILS a message is. */
function detailOf(message: string): { key: (typeof DETAILS)[number][1]; found: RegExpExecArray } | null {
  const detail = message.replace(/^(invalid argument: )+/, "");
  for (const [said, key] of DETAILS) {
    const found = said.exec(detail);
    if (found?.index === 0) return { key, found };
  }
  return null;
}

/** The words for an engine's refusal, or `null` when it says nothing a person can act on. `companySays`: a gift card
 * company's own words for it, which the engine passes only where a person can use them. */
export function detailText(detail: string, companySays: string | null = null): string | null {
  const known = detailOf(detail);
  if (!known) return null;
  const { key, found } = known;
  const { other, ...named } = found.groups ?? {};
  const provider = named.provider ?? other;
  if (key === "errors.provider.declined" && companySays) return t("errors.provider.declinedSaying", { provider, said: companySays });
  return t(key as "errors.provider.busy", { ...named, provider, ...(named.count && { count: Number(named.count) }) } as never);
}

/** Which of DETAILS a refused argument is. */
const detailKey = (e: unknown) => (isAppError(e) && e.code === "invalid_argument" ? detailOf(e.message)?.key : undefined);

const PAID: readonly string[] = ["pay.error.orderStarted", "pay.error.swapSent", "errors.mayBeSent"];

/** An order or a swap refused because a payment for it already went, or may have: it must not be paid again. */
export const alreadyPaid = (e: unknown): boolean => PAID.includes(detailKey(e) ?? "");

/** What the wallet itself has against paying an order, whatever became of the order: its price, or the coins chosen. */
const OWN: readonly string[] = ["pay.error.farOver", "pay.error.waitsForIncoming"];
export const ownRefusal = (e: unknown): string | null => (isAppError(e) && OWN.includes(detailKey(e) ?? "") ? detailText(e.message) : null);

/** Whether `e` says more than that something went wrong: a screen that knows what became of the money says that instead. */
export const saysWhy = (e: unknown): boolean => e instanceof Said || (isAppError(e) && (e.code === "invalid_argument" ? detailText(e.message) !== null : errorKey(e.code) !== null));

/** The sentence for anything a call or a query may throw, never the engine's own words. `fallback`: what the screen
 * says of a refusal without words of its own. */
export const errorMessage = (e: unknown, fallback?: string): string => say(e, fallback, false);

/** `errorMessage`, and beside it what a gift card company itself says of its refusal. Only where nothing is paid yet
 * (signing in, the catalog, placing an order): on an order's own screens its "pay again" would be read as the app's. */
export const companyMessage = (e: unknown, fallback: string): string => say(e, fallback, true);

/** `errorMessage` where an order that may be paid is read or acted on: "the company declined, try again" would sound as if
 * its payment had failed, so `fallback` says what did not work. */
export const orderMessage = (e: unknown, fallback: string): string => (detailKey(e) === "errors.provider.declined" ? fallback : errorMessage(e, fallback));

function say(e: unknown, fallback: string | undefined, quote: boolean): string {
  if (e instanceof Said) return e.message;
  if (!isAppError(e)) return fallback ?? t("errors.unknown");
  if (e.code === "invalid_argument") return detailText(e.message, quote && e.data?.kind === "reason" ? e.data.reason : null) ?? fallback ?? t("errors.notAccepted");
  if (e.code === "shielded.earlier_unchecked" && e.data?.kind === "txid" && e.data.txid === UNREAD_PAYMENTS) return t("pay.earlier.unread.refused");
  const key = errorKey(e.code);
  return key === null ? (fallback ?? t("errors.general", { code: e.code })) : t(key as "errors.notAccepted");
}
