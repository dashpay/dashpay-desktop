//! What the host is told of a sync that does not move: that it is stuck, once, and that
//! it no longer is, whatever ended it.

use dash_spv::network::NetworkEvent;
use dash_spv::{
    BlockHeadersProgress, EventHandler, FilterHeadersProgress, FiltersProgress, SyncProgress,
    SyncState,
};

use super::own_spend_disk_tests::{COIN, fresh_address, funding};
use super::{engine_wallet_recorded, mined};
use crate::standstill::Now;
use crate::{EngineEvent, NetworkSession};

/// Every header is there, the filter headers and the filters are not, and `checked`
/// filters were looked at.
fn short(checked: u32) -> SyncProgress {
    with_headers(530, 530, checked)
}

/// [`short`] with headers up to `tip` of the `target` the peers have.
fn with_headers(tip: u32, target: u32, checked: u32) -> SyncProgress {
    let mut headers = BlockHeadersProgress::default();
    headers.set_state(SyncState::Synced);
    headers.update_tip_height(tip);
    headers.update_target_height(target);
    let mut filter_headers = FilterHeadersProgress::default();
    filter_headers.set_state(SyncState::Syncing);
    filter_headers.update_current_height(520);
    filter_headers.update_target_height(target);
    let mut filters = FiltersProgress::default();
    filters.set_state(SyncState::Syncing);
    filters.update_committed_height(510);
    filters.update_target_height(target);
    filters.add_processed(checked);
    let mut progress = SyncProgress::default();
    progress.update_headers(headers);
    progress.update_filter_headers(filter_headers);
    progress.update_filters(filters);
    progress
}

fn peers(session: &NetworkSession, addresses: &[&str]) {
    session.hub.on_network_event(&NetworkEvent::PeersUpdated {
        addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        best_height: 530,
    });
}

#[test]
fn a_stuck_sync_is_told_when_it_begins_and_when_it_ends() {
    for end in [
        "a checked filter",
        "a block read",
        "the last peer goes",
        "a stop",
    ] {
        let (_dir, engine, session, id, recorder) = engine_wallet_recorded();
        session.hub.set_spv_running(true);
        peers(&session, &["10.0.0.1:9999"]);
        session.hub.on_progress(&short(0));
        // What is said of it from here on, each change once.
        let told = |from: usize| {
            let events = recorder.0.lock().unwrap();
            let stuck = events.iter().skip(from).filter_map(|event| match event {
                EngineEvent::Sync { snapshot, .. } => Some(snapshot.stuck),
                _ => None,
            });
            stuck.collect::<Vec<_>>()
        };
        {
            // All but the last seconds pass at once, the session's own looks do those.
            let mut tracker = session.hub.tracker();
            let mut now = Now::read();
            tracker.look_for_a_standstill(now);
            for _ in 0..595 {
                now.steady += std::time::Duration::from_secs(1);
                now.wall += std::time::Duration::from_secs(1);
                assert!(!tracker.look_for_a_standstill(now), "{end}");
            }
        }
        let from = recorder.len();
        let is = |stuck: bool| move |event: &EngineEvent| matches!(event, EngineEvent::Sync { snapshot, .. } if snapshot.stuck == stuck);
        assert!(recorder.wait_for(from, is(true)), "{end}: it began");
        std::thread::sleep(std::time::Duration::from_millis(2_500));
        let begun: Vec<bool> = told(from).into_iter().filter(|stuck| *stuck).collect();
        assert_eq!(begun, [true], "{end}: said once");

        // A new block is announced, and its header is stored: neither ends it.
        let from = recorder.len();
        for tip in 530..535 {
            for stored in [tip, tip + 1] {
                session.hub.on_progress(&with_headers(stored, tip + 1, 0));
                assert!(session.hub.tracker().snapshot().stuck, "{end}: {stored}");
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
        assert!(told(from).iter().all(|stuck| *stuck), "{end}: new blocks");
        assert!(!told(from).is_empty(), "{end}: they are told");

        let from = recorder.len();
        match end {
            "a checked filter" => session.hub.on_progress(&with_headers(535, 535, 1)),
            "a block read" => {
                let to = fresh_address(&engine, &session, id);
                let paid = funding(7, std::slice::from_ref(&to), COIN);
                mined(&engine, &session, id, 511, vec![paid]);
            }
            "the last peer goes" => peers(&session, &[]),
            _ => session.hub.set_spv_running(false),
        }
        assert!(recorder.wait_for(from, is(false)), "{end}: it ended");
        assert!(told(from).iter().all(|stuck| !stuck), "{end}");
    }
}
