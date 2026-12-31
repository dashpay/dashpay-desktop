//! #550: a shielded spend whose notes are more than one transition carries
//! is refused at its quote and again under the spend's hold, before the
//! grant is redeemed or the library reserves a note. At protocol 14 and 15
//! six notes fit and seven do not, for each of the three spends.

use dpp::shielded::{
    compute_minimum_shielded_fee, compute_shielded_unshield_fee, compute_shielded_withdrawal_fee,
};

use super::super::shielded_bound::max_notes;
use super::*;

#[test]
fn the_library_note_limit_has_the_same_refusal_as_the_quote() {
    let error = pool::spend_error(PlatformWalletError::ShieldedTooManyNotes {
        required_notes: 9,
        max_notes: 7,
    });
    assert_eq!(error.code(), "shielded.too_many_notes");
    assert_eq!(
        error,
        ShieldedError::TooManyNotes {
            notes: 9,
            max: 7,
            most: 0,
        }
    );
}

/// One note's value: the fee of seven actions is under a third of it.
pub(super) const VALUE: u64 = 10 * NOTE;

#[derive(Debug, Clone, Copy)]
pub(super) enum Kind {
    Send,
    ToCore,
    ToPlatform,
}

pub(super) const KINDS: [Kind; 3] = [Kind::Send, Kind::ToCore, Kind::ToPlatform];

impl Kind {
    fn fee_kind(self) -> ShieldedFeeKind {
        match self {
            Kind::Send => ShieldedFeeKind::Base,
            Kind::ToCore => ShieldedFeeKind::Withdrawal,
            Kind::ToPlatform => ShieldedFeeKind::Unshield,
        }
    }

    /// Platform's fee for a spend of this kind of `notes` notes.
    fn fee(self, notes: usize) -> u64 {
        let (actions, v) = (notes.max(2), version(LATEST));
        match self {
            Kind::Send => compute_minimum_shielded_fee(actions, v),
            Kind::ToCore => compute_shielded_withdrawal_fee(actions, v),
            Kind::ToPlatform => compute_shielded_unshield_fee(actions, v),
        }
        .unwrap()
    }
}

/// An amount the largest-first selection covers with exactly `notes`
/// notes of [`VALUE`].
fn needing(notes: u64) -> u64 {
    (notes - 1) * VALUE + VALUE / 2
}

/// A library holding eight notes of [`VALUE`].
fn wallet() -> Arc<FakeShielded> {
    let lib = Arc::new(FakeShielded::default());
    *lib.notes_now.lock().unwrap() = Some((10..18).map(|n| note(n, VALUE)).collect());
    lib
}

pub(super) async fn quote(
    lib: &FakeShielded,
    kind: Kind,
    credits: u64,
) -> Result<super::super::shielded::ShieldedSpendQuote, ShieldedError> {
    match kind {
        Kind::Send => pool::send_quote(lib, &payee_text(), credits).await,
        Kind::ToCore => pool::unshield_quote(lib, credits, None).await,
        Kind::ToPlatform => pool::unshield_to_platform_quote(lib, credits, None).await,
    }
}

pub(super) async fn spend(
    s: &Arc<NetworkSession>,
    wallet: crate::WalletId,
    lib: &FakeShielded,
    kind: Kind,
    credits: u64,
    grant: &str,
) -> Result<ShieldedSpendState, ShieldedError> {
    match kind {
        Kind::Send => (pool::send(
            s,
            wallet,
            lib,
            (&payee_text(), credits),
            None,
            grant,
            Default::default(),
        ))
        .await
        .map(|o| o.state),
        Kind::ToCore => (pool::unshield(
            s,
            wallet,
            lib,
            credits,
            None,
            grant,
            (false, crate::platform::MovePurpose::Own),
        ))
        .await
        .map(|o| o.state),
        Kind::ToPlatform => {
            (pool::unshield_to_platform(s, wallet, lib, credits, None, grant, false))
                .await
                .map(|o| o.state)
        }
    }
}

/// The measured bound (dashpay/platform#5573: seven actions are over the
/// 20,480-byte limit at protocol 14), at every protocol with the pool.
#[test]
fn six_notes_fit_one_shielded_spend_and_seven_do_not() {
    for v in SHIELDED_ACTIVATION_VERSION..=LATEST {
        let v = version(v);
        assert_eq!(v.system_limits.max_state_transition_size, 20_480);
        for kind in KINDS {
            assert_eq!(
                max_notes(kind.fee_kind(), v).unwrap(),
                6,
                "{kind:?} at protocol {}",
                v.protocol_version
            );
        }
    }
}

#[test]
fn a_quote_of_six_notes_passes_and_one_of_seven_says_how_much_fits() {
    let fx = Fixture::new(0);
    let lib = wallet();
    for kind in KINDS {
        assert!(kind.fee(7) < VALUE / 3);
        let six = run(&fx, &lib, move |_, lib| async move {
            quote(&lib, kind, needing(6)).await
        })
        .unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        assert_eq!(six.fee_credits, kind.fee(6), "{kind:?}");

        let seven = run(&fx, &lib, move |_, lib| async move {
            quote(&lib, kind, needing(7)).await
        });
        let most = 6 * VALUE - kind.fee(6);
        assert_eq!(
            seven.unwrap_err(),
            ShieldedError::TooManyNotes {
                notes: 7,
                max: 6,
                most,
            },
            "{kind:?}"
        );
        let at_most = run(&fx, &lib, move |_, lib| async move {
            quote(&lib, kind, most).await
        })
        .unwrap_or_else(|e| panic!("{kind:?}: the most that fits is quoted: {e:?}"));
        assert_eq!(at_most.total_credits, 6 * VALUE, "{kind:?}");
    }
}

/// The spend refuses seven notes before its grant is redeemed or the
/// library is called (it reserves the notes), and sends six.
#[test]
fn a_spend_of_seven_notes_is_refused_before_the_grant_and_six_are_sent() {
    let fx = Fixture::new(0);
    let lib = wallet();
    let wallet_id = fx.wallet;
    for kind in KINDS {
        let grant = fx.grant(10 * VALUE);
        let g = grant.clone();
        let refused = run(&fx, &lib, move |s, lib| async move {
            spend(&s, wallet_id, &lib, kind, needing(7), &g).await
        });
        assert_eq!(code(refused), "shielded.too_many_notes", "{kind:?}");
        assert!(fx.unused(&grant), "{kind:?}: the refusal keeps the grant");
        assert!(
            lib.spent().is_empty(),
            "{kind:?}: nothing reached the library"
        );

        let lease = fx.flow(FlowKind::ShieldedSpend, vec![fx.grant(10 * VALUE)]);
        let l = lease.clone();
        let sent = run(&fx, &lib, move |s, lib| async move {
            spend(&s, wallet_id, &lib, kind, needing(6), &l).await
        });
        assert_eq!(sent.unwrap(), ShieldedSpendState::Done, "{kind:?}");
        assert_eq!(lib.spent().len(), 1, "{kind:?}");
        assert_eq!(
            fx.credits_spent(&lease),
            needing(6) + kind.fee(6),
            "{kind:?}"
        );
        lib.spent.lock().unwrap().clear();
    }
}

/// A pass that splits the notes between the first quote and the spend's
/// hold, so the amount now takes seven, is refused by the quote again under
/// the hold: the grant is kept and nothing reaches the library.
#[test]
fn the_quote_again_under_the_hold_refuses_seven_notes() {
    let fx = Fixture::new(0);
    let wallet_id = fx.wallet;
    for kind in KINDS {
        let lib = Arc::new(FakeShielded::default());
        let credits = 2 * VALUE;
        *lib.notes_now.lock().unwrap() = Some((10..13).map(|n| note(n, VALUE)).collect());
        let grant = fx.grant(10 * VALUE);
        let (s, g, lib2) = (Arc::clone(&fx.s), grant.clone(), Arc::clone(&lib));
        let got = fx.engine.block_on(async move {
            let pass = s.platform.shielded_spends.read().await;
            let call = {
                let (s, lib) = (Arc::clone(&s), Arc::clone(&lib2));
                tokio::spawn(async move { spend(&s, wallet_id, &lib, kind, credits, &g).await })
            };
            tokio::time::sleep(Duration::from_millis(300)).await;
            let split = (20..40).map(|n| note(n, VALUE / 3)).collect();
            *lib2.notes_now.lock().unwrap() = Some(split);
            drop(pass);
            call.await.unwrap()
        });
        assert_eq!(code(got), "shielded.too_many_notes", "{kind:?}");
        assert!(fx.unused(&grant), "{kind:?}: the refusal keeps the grant");
        assert!(
            lib.spent().is_empty(),
            "{kind:?}: nothing reached the library"
        );
    }
}

/// What the library itself refuses at the spend reads as the quote's refusal
/// does: too many notes, and a balance another spend holds.
#[test]
fn the_librarys_own_refusals_keep_their_codes() {
    use platform_wallet::PlatformWalletError as E;
    let many = pool::spend_error(E::ShieldedSpendTooManyNotes { needed: 7, max: 6 });
    let want = ShieldedError::TooManyNotes {
        notes: 7,
        max: 6,
        most: 0,
    };
    assert_eq!(many, want);
    let held = pool::spend_error(E::ShieldedBalanceHeld {
        available: 5,
        held: 9,
        required: Some(8),
    });
    let want = ShieldedError::InsufficientFunds {
        needed: 8,
        available: 5,
    };
    assert_eq!(held, want);
}
