//! What a `dashpay://sign` token action does, in plain words. Every kind has
//! its own, so none is shown by its raw name. Not part of the facade.

use std::collections::BTreeMap;

use dpp::balances::credits::TokenAmount;
use dpp::data_contract::associated_token::token_configuration_item::TokenConfigurationChangeItem;
use dpp::data_contract::associated_token::token_distribution_key::TokenDistributionType;
use dpp::data_contract::associated_token::token_perpetual_distribution::distribution_recipient::TokenDistributionRecipient;
use dpp::data_contract::associated_token::token_perpetual_distribution::methods::v0::TokenPerpetualDistributionV0Accessors;
use dpp::data_contract::change_control_rules::authorized_action_takers::AuthorizedActionTakers;
use dpp::fee::Credits;
use dpp::prelude::Identifier;
use dpp::state_transition::batch_transition::batched_transition::token_burn_from_pool_transition::v0::v0_methods::TokenBurnFromPoolTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_burn_transition::v0::v0_methods::TokenBurnTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_claim_to_pool_transition::v0::v0_methods::TokenClaimToPoolTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_claim_transition::v0::v0_methods::TokenClaimTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_config_update_transition::v0::v0_methods::TokenConfigUpdateTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_destroy_frozen_funds_transition::v0::v0_methods::TokenDestroyFrozenFundsTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_direct_purchase_to_pool_transition::v0::v0_methods::TokenDirectPurchaseToPoolTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_direct_purchase_transition::v0::v0_methods::TokenDirectPurchaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_emergency_action_transition::v0::v0_methods::TokenEmergencyActionTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_freeze_transition::v0::v0_methods::TokenFreezeTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_mint_to_pool_transition::v0::v0_methods::TokenMintToPoolTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_mint_transition::v0::v0_methods::TokenMintTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_set_price_for_direct_purchase_transition::v0::v0_methods::TokenSetPriceForDirectPurchaseTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_shield_transition::v0::v0_methods::TokenShieldTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_transfer_transition::v0::v0_methods::TokenTransferTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_transition::TokenTransition;
use dpp::state_transition::batch_transition::batched_transition::token_unfreeze_transition::v0::v0_methods::TokenUnfreezeTransitionV0Methods;
use dpp::state_transition::batch_transition::batched_transition::token_unshield_transition::v0::v0_methods::TokenUnshieldTransitionV0Methods;
use dpp::tokens::emergency_action::TokenEmergencyAction;
use dpp::tokens::token_pricing_schedule::TokenPricingSchedule;

use super::app_sign_describe::{
    SignField, b58, field, format_credits, format_token_amount, quoted, text_rows,
};
use super::app_sign_system::SystemAction;

/// The most prices of a schedule the sheet lists; the decoded fields hold all.
const MAX_PRICES: usize = 20;

/// How much of a public note the sheet shows.
const MAX_NOTE_CHARS: usize = 256;

/// How much of a change to a token's rules the sheet shows.
const MAX_CHANGE_CHARS: usize = 1024;

/// Platform makes new tokens for a buyer and pays the owner of the token's
/// contract, who need not be the signer.
const SALE: &str =
    "New tokens are made for each buyer, and the Dash goes to the owner of the token's contract.";

/// A shielded part names its owner to nobody, this wallet included.
const HIDDEN: &str =
    "The wallet can't see whose Shielded balance it is. Approve only if you trust the app.";

/// The token an action is on, as its contract names it.
struct Token<'a> {
    name: Option<&'a str>,
    decimals: Option<u8>,
}

impl Token<'_> {
    fn amount(&self, amount: TokenAmount) -> String {
        format_token_amount(amount, self.name, self.decimals)
    }

    fn tokens(&self) -> String {
        self.name.map_or("tokens of this contract".into(), |n| {
            format!("{} tokens", quoted(n))
        })
    }

    /// What one token costs, from the price Platform keeps for its smallest
    /// unit; that unit's own when the contract gives no whole one.
    fn price(&self, unit: Credits) -> (Credits, &'static str) {
        let whole = (self.decimals)
            .and_then(|d| 10u64.checked_pow(d.into()))
            .and_then(|units| unit.checked_mul(units));
        whole.map_or((unit, "per base unit"), |price| (price, "each"))
    }

    fn purchase(&self, count: TokenAmount, price: Credits) -> Vec<SignField> {
        vec![
            field("Token amount", self.amount(count), false),
            field("Total agreed price", format_credits(price), false),
        ]
    }

    fn sale(&self, schedule: Option<&TokenPricingSchedule>) -> (SystemAction, Vec<SignField>) {
        let tokens = self.tokens();
        match schedule {
            Some(TokenPricingSchedule::SinglePrice(unit)) => {
                let (price, per) = self.price(*unit);
                let shown = format!("{} {per}", format_credits(price));
                let mut fields = vec![field("Price", &shown, false)];
                if price != *unit {
                    fields.push(field("Price per base unit", format_credits(*unit), false));
                }
                (
                    SystemAction::moving(
                        format!("List {tokens} for sale for {shown}"),
                        format!("Anyone can buy them at this price. {SALE}"),
                    )
                    .priced(price),
                    fields,
                )
            }
            Some(TokenPricingSchedule::SetPrices(prices)) if !prices.is_empty() => {
                self.sale_by_amount(prices)
            }
            // A schedule without a price sells nothing.
            _ => (
                SystemAction::plain(format!("Take {tokens} off sale")),
                vec![],
            ),
        }
    }

    fn sale_by_amount(
        &self,
        prices: &BTreeMap<TokenAmount, Credits>,
    ) -> (SystemAction, Vec<SignField>) {
        let mut fields: Vec<SignField> = (prices.iter().take(MAX_PRICES))
            .map(|(from, unit)| {
                let (price, per) = self.price(*unit);
                field(
                    format!("From {}", self.amount(*from)),
                    format!("{} {per}", format_credits(price)),
                    false,
                )
            })
            .collect();
        let more = prices.len().saturating_sub(MAX_PRICES);
        if more > 0 {
            fields.push(field("More prices", more.to_string(), false));
        }
        let action = SystemAction::moving(
            format!(
                "List {} for sale, priced by how many are bought",
                self.tokens()
            ),
            format!("Anyone can buy them at these prices. {SALE}"),
        );
        (action.described(more == 0), fields)
    }
}

/// Who gets the right, or the new tokens, that a change to a token's rules
/// gives; `None` for one that gives nobody anything. Every kind of change is
/// named, so a new one is decided here before it can be signed.
fn taker(change: &TokenConfigurationChangeItem) -> Option<String> {
    use TokenConfigurationChangeItem as C;
    let owner = || "The contract's owner".to_owned();
    let identity = |id: &Identifier| format!("Identity {}", b58(id));
    let group = |number: &u16| format!("Group {number} of the contract");
    let who = match change {
        C::ConventionsControlGroup(who)
        | C::ConventionsAdminGroup(who)
        | C::MaxSupplyControlGroup(who)
        | C::MaxSupplyAdminGroup(who)
        | C::PerpetualDistributionControlGroup(who)
        | C::PerpetualDistributionAdminGroup(who)
        | C::NewTokensDestinationIdentityControlGroup(who)
        | C::NewTokensDestinationIdentityAdminGroup(who)
        | C::MintingAllowChoosingDestinationControlGroup(who)
        | C::MintingAllowChoosingDestinationAdminGroup(who)
        | C::ManualMinting(who)
        | C::ManualMintingAdminGroup(who)
        | C::ManualBurning(who)
        | C::ManualBurningAdminGroup(who)
        | C::Freeze(who)
        | C::FreezeAdminGroup(who)
        | C::Unfreeze(who)
        | C::UnfreezeAdminGroup(who)
        | C::DestroyFrozenFunds(who)
        | C::DestroyFrozenFundsAdminGroup(who)
        | C::EmergencyAction(who)
        | C::EmergencyActionAdminGroup(who)
        | C::MarketplaceTradeModeControlGroup(who)
        | C::MarketplaceTradeModeAdminGroup(who)
        | C::MinimumPoolNotesForOutgoingControlGroup(who)
        | C::MinimumPoolNotesForOutgoingAdminGroup(who) => match who {
            AuthorizedActionTakers::NoOne => "Nobody".to_owned(),
            AuthorizedActionTakers::ContractOwner => owner(),
            AuthorizedActionTakers::Identity(id) => identity(id),
            AuthorizedActionTakers::MainGroup => "The contract's main group".to_owned(),
            AuthorizedActionTakers::Group(number) => group(number),
        },
        C::PerpetualDistribution(Some(distribution)) => match distribution.distribution_recipient()
        {
            TokenDistributionRecipient::ContractOwner => owner(),
            TokenDistributionRecipient::Identity(id) => identity(&id),
            TokenDistributionRecipient::EvonodesByParticipation => "Evonodes".to_owned(),
        },
        C::NewTokensDestinationIdentity(Some(id)) => identity(id),
        C::MainControlGroup(Some(number)) => group(number),
        C::TokenConfigurationNoChange
        | C::Conventions(_)
        | C::MaxSupply(_)
        | C::PerpetualDistribution(None)
        | C::NewTokensDestinationIdentity(None)
        | C::MintingAllowChoosingDestination(_)
        | C::MarketplaceTradeMode(_)
        | C::MainControlGroup(None)
        | C::MinimumPoolNotesForOutgoing(_) => return None,
    };
    Some(who)
}

fn distribution(kind: TokenDistributionType) -> SignField {
    let kind = match kind {
        TokenDistributionType::PreProgrammed => "Scheduled",
        TokenDistributionType::Perpetual => "Regular",
        TokenDistributionType::OncePerIdentity => "Once per identity",
    };
    field("Payout", kind, false)
}

/// What `action`, signed by `owner` on the token its contract calls `name`,
/// does, and the fields that show it.
pub(crate) fn describe(
    action: &TokenTransition,
    owner: Identifier,
    name: Option<&str>,
    decimals: Option<u8>,
) -> (SystemAction, Vec<SignField>) {
    use TokenTransition as T;
    let token = Token { name, decimals };
    let tokens = token.tokens();
    let amount = |of| field("Amount", token.amount(of), false);
    let holder = |id| vec![field("Identity", b58(&id), true)];
    let held_by = |id: Identifier| match id == owner {
        true => format!("your {tokens}"),
        false => format!("{tokens} of another identity"),
    };
    let (mut does, mut fields) = match action {
        T::Transfer(t) => {
            let encrypted =
                t.shared_encrypted_note().is_some() || t.private_encrypted_note().is_some();
            let mut fields = vec![
                amount(t.amount()),
                field("Recipient identity", b58(&t.recipient_id()), true),
            ];
            if encrypted {
                fields.push(field("Encrypted note", "Included", false));
            }
            let heading = format!("Transfer {}", token.amount(t.amount()));
            (SystemAction::moves(heading).described(!encrypted), fields)
        }
        T::DirectPurchase(t) => {
            let (count, price) = (t.token_count(), t.total_agreed_price());
            let heading = format!("Buy {} for {}", token.amount(count), format_credits(price));
            (
                SystemAction::moves(heading).priced(price),
                token.purchase(count, price),
            )
        }
        T::SetPriceForDirectPurchase(t) => token.sale(t.price()),
        T::Claim(t) => (
            SystemAction::plain(format!("Claim your {tokens}")),
            vec![distribution(t.distribution_type())],
        ),
        T::Mint(t) => {
            let mut fields = vec![amount(t.amount())];
            if let Some(to) = t.issued_to_identity_id() {
                fields.push(field("Recipient identity", b58(&to), true));
            }
            (
                SystemAction::plain(format!("Mint {}", token.amount(t.amount()))),
                fields,
            )
        }
        T::Burn(t) => (
            SystemAction::moves(format!("Burn {}", token.amount(t.burn_amount()))),
            vec![amount(t.burn_amount())],
        ),
        T::Freeze(t) => {
            let id = t.frozen_identity_id();
            let who = if id == owner { "You" } else { "Its owner" };
            (
                SystemAction::warned(
                    format!("Freeze {}", held_by(id)),
                    format!("{who} can't send them until they are unfrozen."),
                ),
                holder(id),
            )
        }
        T::Unfreeze(t) => {
            let id = t.frozen_identity_id();
            (
                SystemAction::plain(format!("Unfreeze {}", held_by(id))),
                holder(id),
            )
        }
        T::DestroyFrozenFunds(t) => {
            let id = t.frozen_identity_id();
            let does = if id == owner {
                SystemAction::moving(
                    format!("Destroy your frozen {tokens}"),
                    "You lose them for good.",
                )
            } else {
                SystemAction::warned(
                    format!("Destroy the frozen {tokens} of another identity"),
                    "Its owner loses them for good.",
                )
            };
            (does, holder(id))
        }
        T::EmergencyAction(t) => (
            match t.emergency_action() {
                TokenEmergencyAction::Pause => SystemAction::warned(
                    format!("Pause {tokens} for everyone"),
                    "Nobody can send them until they are resumed.",
                ),
                TokenEmergencyAction::Resume => {
                    SystemAction::plain(format!("Resume {tokens} for everyone"))
                }
            },
            vec![],
        ),
        T::ConfigUpdate(t) => {
            let change = t.update_token_configuration_item();
            let mut rows: Vec<_> = taker(change)
                .map(|who| field("Who gets it", who, false))
                .into_iter()
                .collect();
            rows.extend(text_rows("Change", &format!("{change:?}"), MAX_CHANGE_CHARS, true).0);
            (
                SystemAction::warned(
                    format!("Change the rules of {tokens}"),
                    "Approve it only if you know exactly what it does.",
                )
                .described(false),
                rows,
            )
        }
        T::Shield(t) => (
            SystemAction::moving(
                format!("Move {} to a Shielded balance", token.amount(t.amount())),
                HIDDEN,
            )
            .described(false),
            vec![amount(t.amount())],
        ),
        T::Unshield(t) => (
            SystemAction::moves(format!(
                "Move {} out of a Shielded balance",
                token.amount(t.amount())
            ))
            .described(false),
            vec![
                amount(t.amount()),
                field("Recipient identity", b58(&t.recipient_id()), true),
            ],
        ),
        T::ShieldedTransfer(_) => (
            SystemAction::moving(
                format!("Send {tokens} from a Shielded balance"),
                "The wallet can't see how many or who gets them. Approve only if you trust the app.",
            )
            .described(false),
            vec![],
        ),
        T::MintToPool(t) => (
            SystemAction::warned(
                format!("Mint {} to a Shielded balance", token.amount(t.amount())),
                HIDDEN,
            )
            .described(false),
            vec![amount(t.amount())],
        ),
        T::BurnFromPool(t) => (
            SystemAction::moves(format!(
                "Burn {} from a Shielded balance",
                token.amount(t.amount())
            ))
            .described(false),
            vec![amount(t.amount())],
        ),
        T::ClaimToPool(t) => (
            SystemAction::moving(
                format!("Claim your {tokens} to a Shielded balance"),
                HIDDEN,
            )
            .described(false),
            vec![distribution(t.distribution_type())],
        ),
        T::DirectPurchaseToPool(t) => {
            let (count, price) = (t.token_count(), t.total_agreed_price());
            let heading = format!(
                "Buy {} for {} to a Shielded balance",
                token.amount(count),
                format_credits(price)
            );
            (
                SystemAction::moving(heading, HIDDEN).priced(price).described(false),
                token.purchase(count, price),
            )
        }
    };
    if let Some(note) = public_note(action).filter(|note| !note.is_empty()) {
        let (rows, whole) = text_rows("Public note", note, MAX_NOTE_CHARS, false);
        fields.extend(rows);
        if !whole {
            does = does.described(false);
        }
    }
    (does, fields)
}

fn public_note(action: &TokenTransition) -> Option<&String> {
    use TokenTransition as T;
    match action {
        T::Transfer(t) => t.public_note(),
        T::SetPriceForDirectPurchase(t) => t.public_note(),
        T::Claim(t) => t.public_note(),
        T::Mint(t) => t.public_note(),
        T::Burn(t) => t.public_note(),
        T::Freeze(t) => t.public_note(),
        T::Unfreeze(t) => t.public_note(),
        T::DestroyFrozenFunds(t) => t.public_note(),
        T::EmergencyAction(t) => t.public_note(),
        T::ConfigUpdate(t) => t.public_note(),
        T::MintToPool(t) => t.public_note(),
        T::BurnFromPool(t) => t.public_note(),
        T::ClaimToPool(t) => t.public_note(),
        T::DirectPurchase(_)
        | T::Shield(_)
        | T::Unshield(_)
        | T::ShieldedTransfer(_)
        | T::DirectPurchaseToPool(_) => None,
    }
}
