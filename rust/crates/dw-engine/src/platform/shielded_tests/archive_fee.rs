//! Protocol version 16 charges for a transaction's bytes: a payment reviewed
//! before it is active never takes more than was shown.

use super::super::shielded_move::{self as moves, ShieldedSpendKind};
use super::too_many_notes::{KINDS, Kind, VALUE, quote, spend};
use super::*;

fn wallet_at(version: u32, notes: u64) -> Arc<FakeShielded> {
    let lib = FakeShielded::at(version, version);
    *lib.notes_now.lock().unwrap() = Some((10..10 + notes).map(|n| note(n, VALUE)).collect());
    Arc::new(lib)
}

fn quoted(
    fx: &Fixture,
    lib: &Arc<FakeShielded>,
    kind: Kind,
    credits: u64,
) -> Result<super::super::shielded::ShieldedSpendQuote, ShieldedError> {
    run(fx, lib, move |_, lib| async move {
        quote(&lib, kind, credits).await
    })
}

/// It is refused with its approval unused, and the new review shows the fee it
/// then takes. A move to the wallet's own Platform address is refused for good:
/// from version 16 on Platform credits no address of this kind.
#[test]
fn a_payment_reviewed_before_version_16_is_reviewed_again() {
    let fx = Fixture::new(0);
    let wallet = fx.wallet;
    let (before, after) = (wallet_at(15, 3), wallet_at(16, 3));
    for kind in KINDS {
        let credits = VALUE / 2;
        let shown = quoted(&fx, &before, kind, credits).unwrap();
        let grant = fx.grant(shown.grant.max_credits);
        let g = grant.clone();
        let refused = run(&fx, &after, move |s, lib| async move {
            spend(&s, wallet, &lib, kind, credits, &g).await
        });
        let credited = !matches!(kind, Kind::ToPlatform);
        let why = match credited {
            true => "platform.grant_exceeded",
            false => "shielded.spend_refused",
        };
        assert_eq!(code(refused), why, "{kind:?}");
        assert!(fx.unused(&grant), "{kind:?}");
        assert!(after.spent().is_empty(), "{kind:?}");
        if !credited {
            continue;
        }

        let again = quoted(&fx, &after, kind, credits).unwrap();
        assert!(again.fee_credits > shown.fee_credits, "{kind:?}");
        let lease = fx.flow(
            FlowKind::ShieldedSpend,
            vec![fx.grant(again.grant.max_credits)],
        );
        let l = lease.clone();
        let sent = run(&fx, &after, move |s, lib| async move {
            spend(&s, wallet, &lib, kind, credits, &l).await
        });
        assert_eq!(sent.unwrap(), ShieldedSpendState::Done, "{kind:?}");
        assert_eq!(fx.credits_spent(&lease), again.total_credits, "{kind:?}");
        after.spent.lock().unwrap().clear();
    }
}

/// The most that is offered at either version is taken as it stands, with every
/// note and nothing left.
#[test]
fn the_most_that_is_offered_is_quoted() {
    let fx = Fixture::new(0);
    for version in [15, 16] {
        for (kind, spend) in [
            (Kind::Send, ShieldedSpendKind::Send),
            (Kind::ToCore, ShieldedSpendKind::Core),
            (Kind::ToPlatform, ShieldedSpendKind::Platform),
        ] {
            if version == 16 && matches!(kind, Kind::ToPlatform) {
                continue;
            }
            for notes in [1, 3, 6] {
                let lib = wallet_at(version, notes);
                let most = run(&fx, &lib, move |_, lib| async move {
                    moves::most(&*lib, spend, 1).await
                });
                let most = most.unwrap();
                assert!(most.one_every, "{version} {kind:?} {notes}: {most:?}");
                let all = quoted(&fx, &lib, kind, most.one).unwrap();
                assert_eq!(
                    all.total_credits,
                    notes * VALUE,
                    "{version} {kind:?} {notes}"
                );
            }
        }
    }
}
