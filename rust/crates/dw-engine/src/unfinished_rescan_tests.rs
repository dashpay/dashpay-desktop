//! A rescan that has not ended goes on after the next start: until it is through nothing can be
//! sent, and the balance is that of any start.

use key_wallet::wallet::managed_wallet_info::wallet_info_interface::WalletInfoInterface;

use super::super::own_spend_disk_tests::{Accept, prepare};
use super::*;

/// The balance, what can be sent, and whether a payment is refused for the scan.
type Seen = (u64, u64, bool);

impl Wallet {
    fn seen(&self) -> Seen {
        let session = self.session();
        super::super::own_spend_balance_tests::reconciles_done(&self.engine, &session);
        let most = session.max_spendable(self.id, CoinSource::Any, FeeMode::PerKb(1_000));
        let most = self.engine.block_on(most).unwrap();
        let sends = match self.has_its_keys() {
            true => {
                let net = Arc::new(Accept::default());
                let any = CoinSource::Any;
                prepare(&self.engine, &session, self.id, any, COIN / 2, false, &net)
                    .1
                    .map(drop)
            }
            // Without them no payment gets as far as the check that each begins with.
            false => self
                .engine
                .block_on(session.replay_guard(self.id, 0))
                .map(drop),
        };
        let refused = match sends {
            Ok(()) => false,
            Err(EngineError::RescanInProgress) => true,
            Err(e) => panic!("{e:?}"),
        };
        (balances(&session, self.id).total, most, refused)
    }

    /// The scan goes on to `height`.
    fn scans_to(&self, height: u32) {
        let tip = self.tip.replace(height);
        self.scan();
        self.tip.set(tip);
        super::super::own_spend_balance_tests::reconciles_done(&self.engine, &self.session());
    }

    fn has_its_keys(&self) -> bool {
        let purpose = GrantPurpose::Spend { max_duffs: 1 };
        let vault = self.session().vault().clone();
        vault
            .authorize(purpose, Some(&self.id.0), Credential::None)
            .is_ok()
    }

    /// The app is closed and started again.
    fn closed_and_opened(&self) {
        let session = self.session.take().unwrap();
        *self.session.borrow_mut() = Some(reopen(&self.engine, session));
    }

    /// The wallet opened anew from what is stored now.
    fn opened_anew(&self) -> Self {
        let replay = self.session().live().unwrap().replay;
        self.engine.block_on(replay.settled());
        let dir = tempfile::tempdir().unwrap();
        dw_testutil::copy_dir(&self._dir.path().join("data"), &dir.path().join("data"));
        let (engine, session) = super::super::scanned_block_tests::opened_again(dir.path());
        Self {
            _dir: dir,
            engine,
            session: RefCell::new(Some(session)),
            id: self.id,
            coins: self.coins,
            funded: self.funded.clone(),
            tip: self.tip.clone(),
            mined: self.mined.clone(),
        }
    }
}

/// The open wallet is without a coin that its store lists, and a block spends it.
fn wallet_with_a_coin_less() -> (Wallet, u32) {
    let wallet = Wallet::new();
    let coin = wallet.coins[1];
    let owner = &wallet.funded.output[coin.vout as usize].script_pubkey;
    let owner = dashcore::Address::from_script(owner, dashcore::Network::Regtest).unwrap();
    let outputs = vec![(super::super::elsewhere(), COIN - 1_000)];
    let session = wallet.session();
    let gone = super::super::signed_by_wallet(
        &wallet.engine,
        &session,
        wallet.id,
        &owner,
        super::super::spend_of(coin, outputs),
    );
    let (manager, id) = (session.manager().unwrap(), wallet.id);
    wallet.engine.block_on(async move {
        let wm = manager.wallet_manager_arc();
        let mut wm = wm.write().await;
        let core = &mut wm.get_wallet_info_mut(&id.0).unwrap().core_wallet;
        for account in core.accounts.all_funding_accounts_mut() {
            account.utxos.retain(|held, _| *held != coin);
        }
        core.update_balance();
        session.hub.publish_core_balance(id, core);
    });
    wallet.tip.set(wallet.tip.get() + 1);
    wallet.in_the_next_block(&gone);
    let spent_at = wallet.tip.get();
    wallet.tip.set(spent_at + 2);
    wallet.scan();
    wallet.chain_locked();
    (wallet, spent_at)
}

/// What is seen after the start, with the scan before the block that spends the coin, at it,
/// through, and after another start.
fn goes_on(wallet: Wallet, spent_at: u32) -> Vec<Seen> {
    let mut steps = vec![wallet.seen()];
    for height in [spent_at - 1, spent_at] {
        wallet.scans_to(height);
        steps.push(wallet.seen());
    }
    wallet.scan();
    wallet.chain_locked();
    steps.push(wallet.seen());
    wallet.closed_and_opened();
    steps.push(wallet.seen());
    steps
}

#[test]
fn a_rescan_goes_on_after_a_start() {
    let (two, three) = (2 * COIN, 3 * COIN);
    let mut seen = Vec::new();
    for reached in [None, Some(1), Some(0)] {
        for closed in [true, false] {
            let (wallet, spent_at) = wallet_with_a_coin_less();
            assert_eq!(wallet.seen(), (two, two, false));
            assert_eq!(wallet.opened_anew().seen(), (three, three, false));
            let (session, id) = (wallet.session(), wallet.id);
            let s = Arc::clone(&session);
            let rescan = session.on_runtime(async move {
                s.start_rescan(vec![id], FUNDED_AT, |_| FUNDED_AT).await
            });
            wallet.engine.block_on(rescan).unwrap();
            if let Some(before) = reached {
                wallet.scans_to(spent_at - before);
            }
            assert!(wallet.seen().2, "{reached:?}");
            drop(session);
            let wallet = match closed {
                true => {
                    wallet.closed_and_opened();
                    wallet
                }
                false => wallet.opened_anew(),
            };
            seen.push((reached, closed, goes_on(wallet, spent_at)));
        }
    }
    println!("SEEN {seen:#?}");
    let (before, after) = ((three, three, true), (two, two, true));
    let done = (two, two, false);
    for (reached, closed, steps) in seen {
        let first = if reached == Some(0) { after } else { before };
        assert_eq!(
            steps,
            [first, first, after, done, done],
            "{reached:?} {closed}"
        );
    }
}
