//! OS notifications while a phone app is in the background (docs/mobile.md,
//! "Notifications"): a payment received, and a contact request received or
//! accepted, as the official apps post them. The renderer's own announcement
//! (the toast, the bell) cannot run then: the web view is paused. The same
//! engine events drive both: `newTransactions`, read with `tx_notices` and
//! kept as the renderer counts a payment (`isReceivedPayment`), and
//! `dashPayNews`.
//!
//! The words are the renderer's ([`ShellTexts`], sent with `device_set_texts`
//! in the user's language): the shell holds no copy of its own, and posts
//! nothing until the renderer has sent them. What a payment says follows the
//! renderer's rules: no amount in discreet mode, nor while the vault is
//! locked (the amounts are sealed then); and, as the renderer's toast, it is
//! posted once the payment is InstantSend-locked or confirmed, never at first
//! sight, when the payer can still take it back (one alert, and no
//! "Received" for money that never lands). A tap opens what the notification
//! is about ([`super::OpenTarget`], kept by notification id in
//! `shell::mobile`).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dw_engine::{TxNotice, TxStatus, TxStatusKind, TxType};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};
use ts_rs::TS;

use super::OpenTarget;
use super::device::NativeDevice;
use crate::api::social::{DashPayEventInfo, EventKindName};
use crate::bridge::AppEvent;
use crate::state::AppState;

/// The words the shell shows outside the web view, in the renderer's
/// language (its i18n catalog): notifications and launcher shortcuts.
/// `{amount}` and `{who}` are filled in here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShellTexts {
    /// A payment received: "Received {amount}".
    pub received: String,
    /// A payment received, in discreet mode or while locked.
    pub received_discreet: String,
    /// "{who} sent you a contact request".
    pub request_received: String,
    /// "{who} accepted your contact request".
    pub request_accepted: String,
    /// `{who}` for a contact the wallet has no name for.
    pub someone: String,
    pub shortcut_receive: String,
    pub shortcut_send: String,
    pub shortcut_scan: String,
    /// The notifications' category in Android's settings.
    #[serde(default)]
    pub notifications: String,
    /// What the desktop's menus and dialogs say, by their English
    /// ([`super::texts`]); empty on a phone.
    #[serde(default)]
    pub native: super::texts::NativeTexts,
}

static TEXTS: Mutex<Option<ShellTexts>> = Mutex::new(None);

/// Keeps the renderer's words for the notifications.
pub(crate) fn set_texts(texts: ShellTexts) {
    *TEXTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(texts);
}

fn texts() -> Option<ShellTexts> {
    TEXTS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Discreet mode, as the renderer last reported it (`shell_sync`); on
/// until it has, so a payment before the first report shows no amount.
static DISCREET: AtomicBool = AtomicBool::new(true);

/// Follows `shell_sync`'s discreet flag.
pub(crate) fn follow_discreet(shell: &super::Shell) {
    shell.on_sync(Box::new(|sync| {
        DISCREET.store(sync.discreet, Ordering::Relaxed)
    }));
}

/// What counts as a payment to the wallet (the renderer's `isReceivedPayment`).
fn is_payment(n: &TxNotice) -> bool {
    n.amount > 0
        && !n.coinjoin_internal
        && matches!(n.tx_type, TxType::RecvWithAddress | TxType::RecvFromOther)
}

/// `duffs` as the wallet writes an amount; a payment received is above 0.
fn amount(duffs: i64, network: &str) -> String {
    crate::payment_words::amount(u64::try_from(duffs).unwrap_or(0), network)
}

/// A batch's notification: its text and the first payment it names;
/// `None` when nothing in it is a payment.
pub(crate) fn payment_text<'a>(
    notices: &'a [TxNotice],
    network: &str,
    discreet: bool,
    texts: &ShellTexts,
) -> Option<(String, &'a str)> {
    let payments: Vec<_> = notices.iter().filter(|n| is_payment(n)).collect();
    let first = payments.first()?;
    let duffs: i64 = payments.iter().map(|n| n.amount).sum();
    let text = if discreet {
        texts.received_discreet.clone()
    } else {
        texts.received.replace("{amount}", &amount(duffs, network))
    };
    Some((text, &first.txid))
}

/// A batch of payments seen in the background, waiting until each is
/// locked or confirmed (or can no longer land) to be announced.
#[derive(Clone)]
struct Waiting {
    id: u64,
    network: String,
    wallet_id: String,
    wallet: dw_engine::WalletId,
    payments: Vec<TxNotice>,
    /// Since when a payment of it could not be read; given up after
    /// [`UNREAD_GIVE_UP`], as the renderer's toast does.
    unread_since: Option<Instant>,
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());
static NEXT_BATCH: AtomicU64 = AtomicU64::new(0);
const UNREAD_GIVE_UP: Duration = Duration::from_secs(120);
/// Payments a payer never locks nor gets mined would otherwise pile up.
const MAX_WAITING: usize = 64;

fn waiting_batches() -> std::sync::MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

fn waiting(pred: impl Fn(&Waiting) -> bool) -> bool {
    waiting_batches().iter().any(pred)
}

/// Adds `batch`, dropping the oldest past [`MAX_WAITING`].
fn wait_for(batches: &mut Vec<Waiting>, batch: Waiting) {
    batches.push(batch);
    let over = batches.len().saturating_sub(MAX_WAITING);
    batches.drain(..over);
}

/// Applies a re-read of batch `id` (`due`: [`settled`]'s answer; `unread`:
/// a payment of it could not be read): a settled batch is taken out and
/// its payments returned, once, so two reads at once post it once; one
/// still waiting is kept, unless it has been unreadable for
/// [`UNREAD_GIVE_UP`].
fn after_read(
    batches: &mut Vec<Waiting>,
    id: u64,
    due: Option<Vec<TxNotice>>,
    unread: bool,
    now: Instant,
) -> Option<Vec<TxNotice>> {
    let at = batches.iter().position(|w| w.id == id)?;
    if due.is_some() {
        batches.remove(at);
        return due;
    }
    let batch = &mut batches[at];
    batch.unread_since = unread.then(|| *batch.unread_since.get_or_insert(now));
    if batch
        .unread_since
        .is_some_and(|t| now.duration_since(t) >= UNREAD_GIVE_UP)
    {
        batches.remove(at);
    }
    None
}

/// What a payment is now, by its transaction's status (the renderer's
/// `isSettled` / `isDead`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Unread,
    /// Seen, not yet locked or confirmed: the payer can still take it back.
    Pending,
    Settled,
    /// Can no longer land: conflicted, abandoned, not accepted.
    Dead,
}

fn reading(status: &TxStatus) -> Reading {
    if matches!(
        status.kind,
        TxStatusKind::Conflicted | TxStatusKind::Abandoned | TxStatusKind::NotAccepted
    ) {
        Reading::Dead
    } else if status.instant_locked || status.chain_locked || status.confirmations > 0 {
        Reading::Settled
    } else {
        Reading::Pending
    }
}

/// The payments of a batch to announce now: `Some` once every one that can
/// still land is locked or confirmed (empty when none can: nothing is
/// said), `None` while one is unread or can still be taken back.
fn settled(payments: &[TxNotice], read: impl Fn(&str) -> Reading) -> Option<Vec<TxNotice>> {
    let mut due = Vec::new();
    for p in payments {
        match read(&p.txid) {
            Reading::Dead => {}
            Reading::Settled => due.push(p.clone()),
            Reading::Unread | Reading::Pending => return None,
        }
    }
    Some(due)
}

static READING: AtomicBool = AtomicBool::new(false);
static READ_AGAIN: AtomicBool = AtomicBool::new(false);

/// Reads every waiting batch again and announces the ones now locked or
/// confirmed. One read at a time: a call while one runs makes it read once
/// more when it ends.
async fn announce_settled<R: Runtime>(app: AppHandle<R>) {
    READ_AGAIN.store(true, Ordering::SeqCst);
    loop {
        if READING.swap(true, Ordering::SeqCst) {
            return;
        }
        // Cleared however the reads end, a panic included, so later payments are still read.
        struct ReadDone;
        impl Drop for ReadDone {
            fn drop(&mut self) {
                READING.store(false, Ordering::SeqCst);
            }
        }
        let done = ReadDone;
        while READ_AGAIN.swap(false, Ordering::SeqCst) {
            read_waiting(&app).await;
        }
        drop(done);
        if !READ_AGAIN.load(Ordering::SeqCst) {
            return;
        }
    }
}

async fn read_waiting<R: Runtime>(app: &AppHandle<R>) {
    let Some(texts) = texts() else { return };
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(session) = state.session_for_event().await else {
        return;
    };
    let network = session.network().dir_name();
    // A batch of another network's session can no longer be read.
    waiting_batches().retain(|w| w.network == network);
    let batches = waiting_batches().clone();
    for batch in batches {
        let mut reads = HashMap::new();
        for p in &batch.payments {
            if reads.contains_key(&p.txid) {
                continue;
            }
            let read = match session.tx_detail(batch.wallet, p.txid.clone()).await {
                Ok(detail) => reading(&detail.status),
                Err(_) => Reading::Unread,
            };
            reads.insert(p.txid.clone(), read);
        }
        let read = |txid: &str| reads.get(txid).copied().unwrap_or(Reading::Unread);
        let due = settled(&batch.payments, read);
        let unread = batch
            .payments
            .iter()
            .any(|p| read(&p.txid) == Reading::Unread);
        let Some(due) = after_read(
            &mut waiting_batches(),
            batch.id,
            due,
            unread,
            Instant::now(),
        ) else {
            continue;
        };
        let Some((unnamed, txid)) = payment_text(&due, &batch.network, true, &texts) else {
            continue;
        };
        let target = OpenTarget::Transaction {
            wallet_id: batch.wallet_id.clone(),
            txid: txid.to_owned(),
        };
        let (session, texts, network) = (session.clone(), texts.clone(), batch.network.clone());
        let title = move || {
            let locked = !matches!(
                session.vault().status().state,
                dw_vault::LockState::Unlocked
                    | dw_vault::LockState::UnlockedMixingOnly
                    | dw_vault::LockState::Unencrypted
                    | dw_vault::LockState::NoKeys
            );
            let discreet = locked || DISCREET.load(Ordering::Relaxed);
            payment_text(&due, &network, discreet, &texts).map_or(unnamed, |(title, _)| title)
        };
        post(state.shell.device(), title, target).await;
    }
}

/// The engine's event, seen before the renderer's queue: a live payment or
/// a contact request that arrives while `background()` says so becomes a
/// notification, a payment once it is locked or confirmed.
pub(crate) fn observe<R: Runtime>(app: &AppHandle<R>, event: &AppEvent, background: fn() -> bool) {
    match event {
        AppEvent::NewTransactions {
            network,
            wallet_id,
            txids,
            live,
            catch_up,
            ..
        } if background() => {
            let txids: Vec<_> = txids
                .iter()
                .zip(live)
                // The renderer's `toAnnounce`: all of a live batch; of a
                // catch-up batch, only what the engine learned of live.
                .filter(|(_, live)| !*catch_up || **live)
                .filter_map(|(t, _)| crate::dto::parse_txid(t).ok())
                .collect();
            let Ok(wallet) = crate::state::parse_wallet_id(wallet_id) else {
                return;
            };
            if txids.is_empty() {
                return;
            }
            let (app, network, wallet_id) = (app.clone(), network.clone(), wallet_id.clone());
            tauri::async_runtime::spawn(async move {
                if texts().is_none() {
                    return;
                }
                let Some(state) = app.try_state::<AppState>() else {
                    return;
                };
                let Some(session) = state.session_for_event().await else {
                    return;
                };
                let Ok(notices) = session.tx_notices(wallet, txids).await else {
                    return;
                };
                let payments: Vec<_> = notices.into_iter().filter(is_payment).collect();
                if payments.is_empty() {
                    return;
                }
                wait_for(
                    &mut waiting_batches(),
                    Waiting {
                        id: NEXT_BATCH.fetch_add(1, Ordering::Relaxed),
                        network,
                        wallet_id,
                        wallet,
                        payments,
                        unread_since: None,
                    },
                );
                announce_settled(app).await;
            });
        }
        // A lock or a confirmation comes as a history change; a new session
        // reads everything again. (Dropped events cannot hide one: this runs
        // on the engine's events, before the renderer's queue.)
        AppEvent::HistoryChanged { wallet_id, .. } | AppEvent::Balances { wallet_id, .. }
            if waiting(|w| w.wallet_id == *wallet_id) =>
        {
            tauri::async_runtime::spawn(announce_settled(app.clone()));
        }
        AppEvent::SessionOpened { .. } if waiting(|_| true) => {
            tauri::async_runtime::spawn(announce_settled(app.clone()));
        }
        AppEvent::SessionClosed { network } => {
            waiting_batches().retain(|w| w.network != *network);
        }
        AppEvent::DashPayNews {
            wallet_id,
            identity,
            events,
            ..
        } if background() => {
            let (app, wallet_id, identity, events) = (
                app.clone(),
                wallet_id.clone(),
                identity.clone(),
                events.clone(),
            );
            tauri::async_runtime::spawn(async move {
                let Some(texts) = texts() else { return };
                let Some(state) = app.try_state::<AppState>() else {
                    return;
                };
                let names = state.dashpay(&wallet_id).await.ok();
                let until = Instant::now() + NAME_WAIT;
                for e in events.iter().filter(|e| announced(e)) {
                    let Some(contact) = e.contact.clone() else {
                        continue;
                    };
                    let who = match &names {
                        Some(d) => named(d, &identity, &contact, until).await,
                        None => texts.someone.clone(),
                    };
                    let text = request_text(e.kind, &who, &texts);
                    let target = OpenTarget::Contact {
                        wallet_id: wallet_id.clone(),
                        contact,
                    };
                    post(state.shell.device(), move || text, target).await;
                }
            });
        }
        _ => {}
    }
}

/// The DashPay news the official apps announce: a contact request received
/// or accepted (IOS-116; Android's DashPay channel).
fn announced(e: &DashPayEventInfo) -> bool {
    matches!(
        e.kind,
        EventKindName::RequestReceived | EventKindName::RequestAccepted
    )
}

fn request_text(kind: EventKindName, who: &str, texts: &ShellTexts) -> String {
    let template = match kind {
        EventKindName::RequestAccepted => &texts.request_accepted,
        _ => &texts.request_received,
    };
    template.replace("{who}", &isolated(who, template))
}

/// How long one event's notifications wait for the usernames the wallet does
/// not know yet, as a new requester's: asked for by the first read, then read
/// again.
const NAME_WAIT: Duration = Duration::from_secs(4);
const NAME_READ_EVERY: Duration = Duration::from_millis(500);

/// Who `contact` is, in one line ([`who`]); a missing username is waited for
/// `until` then.
async fn named(
    dashpay: &dw_engine::platform::DashPay,
    identity: &str,
    contact: &str,
    until: Instant,
) -> String {
    let read = || crate::api::social::contact_names(dashpay, identity, contact).unwrap_or_default();
    let mut names = read();
    while names.1.is_none() && Instant::now() < until {
        tokio::time::sleep(NAME_READ_EVERY).await;
        names = read();
    }
    who(names.0.as_deref(), names.1.as_deref(), contact)
}

/// A person as one line of text (the renderer's `fullName`,
/// contacts/model.ts): the display name they chose with their `@username`
/// beside it, or the short identity id while there is none; without a
/// display name, that alone.
fn who(display_name: Option<&str>, username: Option<&str>, id: &str) -> String {
    let handle = username.map_or_else(|| short_id(id), |name| format!("@{name}"));
    match display_name {
        None => handle,
        Some(name) if name.chars().any(is_rtl) => {
            format!("\u{2068}{name}\u{2069} (\u{2066}{handle}\u{2069})")
        }
        Some(name) => format!("{name} ({handle})"),
    }
}

/// An identity id cut to its ends, as the renderer's `shortId`.
pub(crate) fn short_id(id: &str) -> String {
    match (
        id.get(..6),
        id.len().checked_sub(4).and_then(|at| id.get(at..)),
    ) {
        (Some(start), Some(end)) if id.len() > 12 => format!("{start}…{end}"),
        _ => id.to_owned(),
    }
}

fn is_rtl(c: char) -> bool {
    matches!(c, '\u{200F}' | '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' | '\u{10800}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
}

/// `who` set apart from the sentence, as the renderer shows a value
/// (i18n/core.ts `show`), when it or the sentence holds right-to-left
/// letters, so neither reorders the other.
fn isolated(who: &str, sentence: &str) -> String {
    if who.chars().chain(sentence.chars()).any(is_rtl) {
        format!("\u{2068}{who}\u{2069}")
    } else {
        who.to_owned()
    }
}

/// Posts `title`, unless the app is back in front without a `Resumed` (iOS
/// after Control Center): the toast and the bell say it then. `title` is asked
/// last, right before the system is.
async fn post(
    device: std::sync::Arc<dyn NativeDevice>,
    title: impl FnOnce() -> String + Send + 'static,
    target: OpenTarget,
) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if device.foreground() {
            return;
        }
        // The text is the title: a collapsed notification shows only that, under the app's name.
        if let Err(e) = device.notify(&title(), "", Some(&target)) {
            eprintln!("dw-notices: not shown: {e:?}");
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(txid: &str, amount: i64, tx_type: TxType, coinjoin_internal: bool) -> TxNotice {
        TxNotice {
            txid: txid.to_owned(),
            record_index: 0,
            amount,
            timestamp: None,
            tx_type,
            address: None,
            label: None,
            coinjoin_internal,
        }
    }

    fn texts() -> ShellTexts {
        ShellTexts {
            received: "Reçu {amount}".into(),
            received_discreet: "Paiement reçu".into(),
            request_received: "{who} vous a envoyé une demande".into(),
            request_accepted: "{who} a accepté".into(),
            someone: "Quelqu'un".into(),
            shortcut_receive: "Recevoir".into(),
            shortcut_send: "Envoyer".into(),
            shortcut_scan: "Scanner".into(),
            notifications: "Notifications".into(),
            native: Default::default(),
        }
    }

    #[test]
    fn payments_are_announced_in_the_renderers_words() {
        let t = texts();
        let paid = notice("a", 150_000_000, TxType::RecvWithAddress, false);
        let from_other = notice("b", 1_000, TxType::RecvFromOther, false);
        assert_eq!(
            payment_text(std::slice::from_ref(&paid), "testnet", false, &t),
            Some(("Reçu 1.50 tDASH".to_owned(), "a"))
        );
        let both = [
            notice("x", -5, TxType::SendToAddress, false),
            paid.clone(),
            from_other,
        ];
        assert_eq!(
            payment_text(&both, "mainnet", false, &t),
            Some(("Reçu 1.50001 DASH".to_owned(), "a"))
        );
        assert_eq!(
            payment_text(&[paid], "testnet", true, &t),
            Some(("Paiement reçu".to_owned(), "a"))
        );
        for other in [
            notice("c", -5_000, TxType::SendToAddress, false),
            notice("c", 5_000, TxType::RecvWithCoinJoin, false),
            notice("c", 5_000, TxType::RecvWithAddress, true),
            notice("c", 5_000, TxType::SendToSelf, false),
        ] {
            assert_eq!(payment_text(&[other], "testnet", false, &t), None);
        }
    }

    #[test]
    fn a_payment_is_announced_once_locked_or_confirmed_never_at_first_sight() {
        let status = |kind, confirmations, instant_locked, chain_locked| TxStatus {
            kind,
            confirmations,
            instant_locked,
            chain_locked,
            matures_in: None,
            dropped: None,
        };
        use TxStatusKind::*;
        assert_eq!(
            reading(&status(Unconfirmed, 0, false, false)),
            Reading::Pending
        );
        assert_eq!(
            reading(&status(Unconfirmed, 0, true, false)),
            Reading::Settled
        );
        assert_eq!(
            reading(&status(Confirming, 1, false, false)),
            Reading::Settled
        );
        assert_eq!(
            reading(&status(Confirmed, 6, false, true)),
            Reading::Settled
        );
        for dead in [Conflicted, Abandoned, NotAccepted] {
            assert_eq!(reading(&status(dead, 0, true, false)), Reading::Dead);
        }

        let paid = [
            notice("a", 100, TxType::RecvWithAddress, false),
            notice("b", 200, TxType::RecvFromOther, false),
        ];
        let one = |a: Reading, b: Reading| move |t: &str| if t == "a" { a } else { b };
        assert_eq!(
            settled(&paid, one(Reading::Pending, Reading::Pending)),
            None
        );
        assert_eq!(
            settled(&paid, one(Reading::Settled, Reading::Pending)),
            None
        );
        assert_eq!(settled(&paid, one(Reading::Settled, Reading::Unread)), None);
        assert_eq!(
            settled(&paid, one(Reading::Settled, Reading::Settled)),
            Some(paid.to_vec())
        );
        assert_eq!(
            settled(&paid, one(Reading::Dead, Reading::Settled)),
            Some(vec![paid[1].clone()])
        );
        assert_eq!(
            settled(&paid, one(Reading::Dead, Reading::Dead)),
            Some(vec![])
        );
    }

    fn batch(id: u64) -> Waiting {
        Waiting {
            id,
            network: "testnet".into(),
            wallet_id: "w".into(),
            wallet: dw_engine::WalletId([0; 32]),
            payments: vec![notice("a", 100, TxType::RecvWithAddress, false)],
            unread_since: None,
        }
    }

    #[test]
    fn a_waiting_batch_posts_once_and_is_given_up_when_unreadable() {
        let t0 = Instant::now();
        let secs = Duration::from_secs;
        let mut list = vec![batch(1), batch(2)];
        assert_eq!(after_read(&mut list, 1, None, false, t0), None);
        assert_eq!(list.len(), 2);
        // Settled: taken out and returned once; a second read finds nothing to post.
        let paid = list[0].payments.clone();
        assert_eq!(
            after_read(&mut list, 1, Some(paid.clone()), false, t0),
            Some(paid.clone())
        );
        assert_eq!(after_read(&mut list, 1, Some(paid), false, t0), None);
        assert_eq!(list.iter().map(|w| w.id).collect::<Vec<_>>(), [2]);
        // Unreadable: the clock starts at the first failed read, a good read resets it.
        assert_eq!(after_read(&mut list, 2, None, true, t0), None);
        assert_eq!(list[0].unread_since, Some(t0));
        after_read(&mut list, 2, None, true, t0 + secs(60));
        assert_eq!(list[0].unread_since, Some(t0));
        after_read(&mut list, 2, None, false, t0 + secs(90));
        assert_eq!(list[0].unread_since, None);
        let t1 = t0 + secs(100);
        after_read(&mut list, 2, None, true, t1);
        after_read(&mut list, 2, None, true, t1 + UNREAD_GIVE_UP - secs(1));
        assert_eq!(list.len(), 1);
        after_read(&mut list, 2, None, true, t1 + UNREAD_GIVE_UP);
        assert!(list.is_empty());
    }

    #[test]
    fn the_waiting_list_keeps_the_newest_batches() {
        let mut list = Vec::new();
        for id in 0..MAX_WAITING as u64 + 3 {
            wait_for(&mut list, batch(id));
        }
        assert_eq!(list.len(), MAX_WAITING);
        assert_eq!(list[0].id, 3);
    }

    #[test]
    fn a_person_is_named_with_their_username_or_id() {
        let id = "BzGVcNQ5rGSPQcqs6vFmQ1sQFMTHr6BNWhGgSV7cQ2oA";
        assert_eq!(who(Some("Bob"), Some("bob"), id), "Bob (@bob)");
        assert_eq!(who(Some("bob"), None, id), "bob (BzGVcN…Q2oA)");
        assert_eq!(who(None, Some("bob"), id), "@bob");
        assert_eq!(who(None, None, id), "BzGVcN…Q2oA");
        assert_eq!(who(None, None, "short"), "short");
        assert_eq!(
            who(Some("דנה"), Some("dana"), id),
            "\u{2068}דנה\u{2069} (\u{2066}@dana\u{2069})"
        );
    }

    #[test]
    fn contact_requests_are_announced_by_name() {
        let t = texts();
        assert_eq!(
            request_text(EventKindName::RequestReceived, "alice", &t),
            "alice vous a envoyé une demande"
        );
        assert_eq!(
            request_text(EventKindName::RequestAccepted, "bob", &t),
            "bob a accepté"
        );
        assert_eq!(
            request_text(EventKindName::RequestReceived, "דנה", &t),
            "\u{2068}דנה\u{2069} vous a envoyé une demande"
        );
        let arabic = ShellTexts {
            request_accepted: "قبل {who} الطلب".into(),
            ..texts()
        };
        assert_eq!(
            request_text(EventKindName::RequestAccepted, "bob", &arabic),
            "قبل \u{2068}bob\u{2069} الطلب"
        );
        let event = |kind| DashPayEventInfo {
            id: 1,
            kind,
            contact: Some("c".into()),
            reference: None,
            at: 0,
            read_at: None,
        };
        assert!(announced(&event(EventKindName::RequestReceived)));
        assert!(announced(&event(EventKindName::RequestAccepted)));
        assert!(!announced(&event(EventKindName::ContactEstablished)));
        assert!(!announced(&event(EventKindName::PaymentReceived)));
    }

    #[test]
    fn a_payments_text_is_the_one_for_the_moment_it_is_posted() {
        use std::sync::Arc;

        /// A phone that locks before the post.
        #[derive(Default)]
        struct Phone {
            locked: Arc<AtomicBool>,
            posted: Mutex<Vec<String>>,
        }
        impl NativeDevice for Phone {
            fn info(&self) -> crate::shell::device::DeviceInfo {
                unreachable!()
            }
            fn foreground(&self) -> bool {
                self.locked.store(true, Ordering::SeqCst);
                false
            }
            fn notify(
                &self,
                title: &str,
                _body: &str,
                _target: Option<&OpenTarget>,
            ) -> crate::shell::device::DeviceResult<()> {
                self.posted.lock().unwrap().push(title.to_owned());
                Ok(())
            }
        }

        let phone = Arc::new(Phone::default());
        let locked = phone.locked.clone();
        let title = move || {
            let paid = notice("a", 150_000_000, TxType::RecvWithAddress, false);
            let discreet = locked.load(Ordering::SeqCst);
            let text = payment_text(std::slice::from_ref(&paid), "testnet", discreet, &texts());
            text.unwrap().0
        };
        let target = OpenTarget::Transaction {
            wallet_id: "w".into(),
            txid: "a".into(),
        };
        tauri::async_runtime::block_on(post(phone.clone(), title, target));
        assert_eq!(*phone.posted.lock().unwrap(), ["Paiement reçu"]);
    }
}
