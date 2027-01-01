//! Which of a wallet's payments bought a gift card, read from the orders it
//! keeps: no seller is contacted, whether or not its cards are still on.

use std::sync::Arc;

use dw_engine::NetworkSession;
use dw_vault::LockState;

use super::store::{self, WalletStore, blocking, storage_error};
use super::{GiftCardPayment, GiftCardSeller, bitrefill_commands, cardsrelay_commands, check_session, ctx_commands, fail, logo_cache_dir};
use crate::error::AppError;
use crate::state::{AppState, parse_wallet_id};

/// An order as its payment shows it.
pub(super) struct Bought {
    pub seller: GiftCardSeller,
    pub order_id: String,
    pub merchant_name: String,
    /// The seller's id for the merchant, when the order keeps it.
    pub merchant_id: Option<String>,
    /// Where the merchant's logo is, when the order keeps it.
    pub logo: Option<String>,
    pub minor: Option<u32>,
    pub currency: String,
    pub cards: u32,
    /// The payment the order recorded itself; else the one bound to `key`.
    pub txid: Option<String>,
    pub key: [u8; 32],
}

fn bought(store: &WalletStore, key: &str, value: &str) -> Option<Bought> {
    store::bought(store, key, value)
        .or_else(|| ctx_commands::bought(store, key, value))
        .or_else(|| bitrefill_commands::bought(store, key, value))
        .or_else(|| cardsrelay_commands::bought(store, key, value))
}

pub(super) async fn gift_card_payments(state: &AppState, wallet_id: &str) -> Result<Vec<GiftCardPayment>, AppError> {
    let wallet = parse_wallet_id(wallet_id)?;
    let (session, _) = state.session_and_epoch().await?;
    let open = || matches!(session.vault().status().state, LockState::Unlocked | LockState::Unencrypted);
    if !open() {
        return Err(locked());
    }
    let rows = session.gift_card_rows(wallet).await.map_err(|_| storage_error())?;
    let store = WalletStore::new(Arc::clone(&session), wallet);
    let orders = blocking(move || Ok(rows.iter().filter_map(|(key, value)| bought(&store, key, value)).collect::<Vec<_>>())).await?;
    let unrecorded: Vec<[u8; 32]> = orders.iter().filter(|o| o.txid.is_none()).map(|o| o.key).collect();
    let recorded = session.invoice_payments(&unrecorded).await.map_err(|_| storage_error())?;
    let mut payments = Vec::new();
    for order in orders {
        let Some(txid) = order.txid.clone().or_else(|| recorded.get(&order.key).cloned()) else { continue };
        let logo = kept_logo(state, &session, &order).await;
        payments.push(GiftCardPayment {
            txid,
            seller: order.seller,
            order_id: order.order_id,
            merchant_name: order.merchant_name,
            minor: order.minor,
            currency: order.currency,
            cards: order.cards,
            logo,
        });
    }
    // Orders a lock closed meanwhile read as none.
    if !open() {
        return Err(locked());
    }
    check_session(state, &session)?;
    Ok(payments)
}

fn locked() -> AppError {
    fail("Unlock the wallet to use gift cards.")
}

/// The order's logo, from this computer only: at the address the order keeps,
/// or for an older one, where a catalog read since says it is.
async fn kept_logo(state: &AppState, session: &NetworkSession, order: &Bought) -> Option<String> {
    let cards = &state.gift_cards;
    let dir = logo_cache_dir(&state.data_root);
    let ctx = ctx_commands::ctx_logos(state, session);
    let logos = match order.seller {
        GiftCardSeller::Piggy => &cards.logos,
        GiftCardSeller::Ctx => ctx,
        GiftCardSeller::Bitrefill => &cards.bitrefill_logos,
        GiftCardSeller::Cardsrelay => &cards.cardsrelay_logos,
    };
    let kept = order.logo.clone().or_else(|| logos.address(order.merchant_id.as_deref()?));
    if let Some(address) = kept
        && let Some(logo) = logos.on_disk(&address, &dir).await
    {
        return Some(logo);
    }
    // The gift card page downloads one seller's logo of a merchant both sell. The other two
    // sell in several countries, where one name can be two companies.
    let others = match order.seller {
        GiftCardSeller::Piggy => [&cards.logos, ctx],
        GiftCardSeller::Ctx => [ctx, &cards.logos],
        GiftCardSeller::Bitrefill | GiftCardSeller::Cardsrelay => return None,
    };
    for logos in others {
        if let Some(address) = logos.address_named(&order.merchant_name, &dir).await
            && let Some(logo) = logos.on_disk(&address, &dir).await
        {
            return Some(logo);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::ipc_tests::Demo;

    /// Writes `order` sealed as the seller's own code does, in the row `key`.
    async fn keep(session: &Arc<NetworkSession>, wallet: dw_engine::WalletId, key: &str, purpose: &str, order: serde_json::Value) {
        let sealed = WalletStore::new(Arc::clone(session), wallet).seal_ctx(purpose, &order).unwrap();
        session.write_gift_card_rows(vec![(wallet, key.to_owned(), Some(sealed))]).await.unwrap();
    }

    #[test]
    fn every_sellers_paid_order_names_its_payment_with_no_seller_on_or_signed_in() {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let id = created["walletId"].as_str().unwrap().to_owned();
        let wallet: dw_engine::WalletId = id.parse().unwrap();
        let state = demo.state();
        assert_eq!(demo.ok("gift_card_payments", json!({ "walletId": id })), json!([]));
        let mut png = Vec::new();
        image::RgbaImage::new(8, 8).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        tauri::async_runtime::block_on(async {
            let (session, _) = state.session_and_epoch().await.unwrap();
            keep(&session, wallet, "giftcards.piggy.order.a", "giftcards.piggy.order", json!({
                "account": "acct",
                "view": { "id": "pg-1", "name": "Hudson Market", "cents": 7500, "quantity": 3, "expiresAt": 0, "invoice": null, "txid": "aa" },
            })).await;
            keep(&session, wallet, "giftcards.ctx.order.b", "giftcards.ctx.order", json!({
                "email": "buyer@example.com", "created_at": 5,
                "view": { "id": "ctx-1", "merchantName": "Regal", "cents": null, "status": "fulfilled", "invoice": null, "request": null, "txid": null, "paymentUnknown": false, "createdAt": 5, "expiresAt": 0 },
            })).await;
            keep(&session, wallet, "giftcards.ctx.order.c", "giftcards.ctx.order", json!({
                "email": "buyer@example.com", "created_at": 6,
                "view": { "id": "ctx-unpaid", "merchantName": "Regal", "cents": 500, "status": "unpaid", "invoice": null, "request": null, "txid": null, "paymentUnknown": false, "createdAt": 6, "expiresAt": 0 },
            })).await;
            keep(&session, wallet, "giftcards.bitrefill.order.d", "giftcards.bitrefill.order", json!({
                "access_token": null,
                "view": { "id": "br-1", "merchantId": "albertsons-usa", "merchantName": "Albertsons", "currency": "USD", "faceMinor": 5000, "status": "complete", "invoice": null, "txid": "bb", "country": "US", "createdAt": 7, "expiresAt": 0 },
            })).await;
            let address = "https://assets.cardsrelay.com/brand-images/kfc.png";
            super::super::logo::write_disk_cache(&logo_cache_dir(&state.data_root), &reqwest::Url::parse(address).unwrap(), &png);
            keep(&session, wallet, "giftcards.cardsrelay.order.e", "giftcards.cardsrelay.order", json!({
                "email": "buyer@example.com", "logo": address,
                "view": { "id": "cr-1", "merchantId": "m-range", "merchantName": "KFC", "cents": 1000, "currency": "USD", "paymentCents": null, "discountBps": null, "status": "fulfilled", "reason": null, "network": "core", "invoice": null, "txid": "cc", "paymentUnknown": false, "refundAddress": null, "country": null, "createdAt": 8, "expiresAt": 0 },
            })).await;
            // An order row that can't be read leaves the others.
            session.write_gift_card_rows(vec![(wallet, "giftcards.ctx.order.f".to_owned(), Some("damaged".to_owned()))]).await.unwrap();
            dw_engine::test_support::bind_invoice_payment(&session, ctx_commands::ctx_invoice_key("ctx-1"), "dd");
        });
        let mut payments = demo.ok("gift_card_payments", json!({ "walletId": id })).as_array().unwrap().clone();
        payments.sort_by_key(|p| p["txid"].as_str().unwrap().to_owned());
        let logo = payments[2]["logo"].take();
        if cfg!(windows) {
            assert_eq!(logo, json!(null), "Windows keeps logos in memory only: dw_fs::PrivateCacheDir is Unix-only");
        } else {
            assert!(logo.as_str().unwrap().starts_with("data:image/png;base64,"), "read at the address the order keeps");
        }
        let shown = |txid: &str, seller: &str, order: &str, name: &str, minor: Option<u32>, cards: u32| json!({
            "txid": txid, "seller": seller, "orderId": order, "merchantName": name, "minor": minor, "currency": "USD", "cards": cards, "logo": null,
        });
        assert_eq!(payments, [
            shown("aa", "piggy", "pg-1", "Hudson Market", Some(7500), 3),
            shown("bb", "bitrefill", "br-1", "Albertsons", Some(5000), 1),
            shown("cc", "cardsrelay", "cr-1", "KFC", Some(1000), 1),
            shown("dd", "ctx", "ctx-1", "Regal", None, 1),
        ]);
    }
}
