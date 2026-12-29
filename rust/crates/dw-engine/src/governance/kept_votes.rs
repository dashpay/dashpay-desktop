//! The wallet's votes no peer has taken yet, on disk (MG-05 §5). A vote cast
//! with no peer connected is promised for the reconnect, so each vote is kept
//! in its wallet's local scope of `app.sqlite`, written before it is
//! announced: one that cannot be written is refused. The relay queue itself
//! is in memory and holds a kept vote only while governance is synced with a
//! peer and the voting deadline it was cast before (the next superblock's
//! cutoff) is ahead: past it, it would vote on a payment the user did not
//! decide on then. A peer has a vote once it fetched or announced it.
//!
//! One row per masternode and proposal ([`State`]): a newer vote takes the
//! older one's place in the same write, so no restart finds both. A vote sent
//! long after it was cast leaves the time a peer took it, which its next
//! change has to wait an hour from. One dropped unsent stays as missed, and
//! the vote it had replaced counts again, until the masternode votes again or
//! a superblock cycle passed.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use dashcore::OutPoint;
use dw_governance::clock;
use dw_governance::params::{GovernanceParams, VOTE_UPDATE_MIN_SECS};
use dw_governance::store::VoteRejection;
use dw_governance::vote::GovernanceVote;
use serde::{Deserialize, Serialize};

use super::Governance;
use super::reads::{is_proposal, now};
use crate::{EngineError, WalletId};

/// A kept vote's key, by its hash.
const PREFIX: &str = "governance.vote.";

/// The local scope of a vote signed elsewhere (`relay_vote`), which names no
/// wallet.
const NO_WALLET: &str = "governance";

/// A vote taken later than this after its own time waited to be sent.
const WAITED: i64 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    /// The vote as it is relayed, hex.
    vote: String,
    /// The block height from which it is no longer sent.
    until: u32,
    state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    /// No peer took it yet.
    Waiting,
    /// A peer took it at this time.
    Sent { at: i64 },
    /// Dropped unsent.
    Missed,
}

/// A vote this process put in the store itself: the store having it says
/// nothing about the network.
#[derive(Debug, Clone, Copy)]
pub(super) struct Own {
    slot: Slot,
    until: u32,
    /// A peer took it.
    taken: bool,
}

/// Whose vote on what: the masternode's collateral and the proposal.
type Slot = (OutPoint, [u8; 32]);

fn slot(vote: &GovernanceVote) -> Slot {
    (vote.masternode_outpoint, vote.parent_hash)
}

/// What becomes of a kept row.
enum Next {
    /// As it is, for this run.
    Keep,
    /// As it is, and look again.
    Wait,
    Drop,
    Now(State),
}

/// The deadline of a vote cast at `height`.
fn deadline(p: &GovernanceParams, height: u32) -> u32 {
    let cutoff = clock::clock(p, height, 0).voting_cutoff;
    match height < cutoff {
        true => cutoff,
        false => cutoff + p.superblock_cycle,
    }
}

/// A row's content and its vote; `None` for one that does not read.
fn read(row: &str) -> Option<(Kept, GovernanceVote)> {
    let kept: Kept = serde_json::from_str(row).ok()?;
    let vote = GovernanceVote::decode(&hex::decode(&kept.vote).ok()?).ok()?;
    Some((kept, vote))
}

fn key(hash: &[u8; 32]) -> String {
    format!("{PREFIX}{}", hex::encode(hash))
}

/// See [`KeptVotes::turn`].
pub(super) type Turn<'a> = tokio::sync::MutexGuard<'a, ()>;

/// The kept votes of the facade's session.
pub(super) struct KeptVotes<'a>(pub(super) &'a Governance);

impl KeptVotes<'_> {
    /// The tip and the chain's estimated height now, once the tip's time is
    /// read: a wallet offline for long is behind a deadline its tip does not
    /// show.
    fn heights(&self) -> Option<(u32, u32)> {
        let tracker = self.0.session.hub.tracker();
        let (tip, time) = (tracker.tip_height()?, tracker.current_tip_time()?);
        let now = crate::events::unix_now();
        Some((tip, clock::estimated_height(tip, time, now)))
    }

    /// The turn to vote, taken before the store takes a new vote: no look at
    /// the kept ones runs until it is sent. What a peer took since the last
    /// look counts from now, for the hour to its next change.
    pub(super) async fn turn(&self) -> Turn<'_> {
        let rt = &self.0.session.governance;
        let turn = rt.kept_turn.lock().await;
        let taken: Vec<_> = (rt.own_votes().iter_mut())
            .filter(|(hash, own)| !own.taken && rt.shared.vote_fetched(hash))
            .map(|(hash, own)| {
                own.taken = true;
                *hash
            })
            .collect();
        for hash in taken {
            rt.shared.store().own_vote_taken(&hash, now());
        }
        turn
    }

    /// Keeps `votes`, which the store took in this turn, and has them
    /// announced: at once with a peer connected, else at a reconnect. For
    /// each, the peers it was announced to, or why it was refused and taken
    /// out of the store.
    pub(super) async fn send(
        &self,
        _turn: Turn<'_>,
        wallet: Option<WalletId>,
        votes: &[GovernanceVote],
    ) -> Vec<Result<u32, &'static str>> {
        let rt = &self.0.session.governance;
        let kept = self.keep(wallet, votes).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "votes could not be kept");
            vec![Err("not_kept"); votes.len()]
        });
        let relaying = rt.relaying();
        let sent = (votes.iter().zip(kept))
            .map(|(vote, until)| {
                let hash = vote.hash();
                let until = until.inspect_err(|_| {
                    rt.shared.store().drop_vote(&vote.parent_hash, &hash);
                })?;
                let slot = slot(vote);
                let replaced: Vec<_> = {
                    let mut own = rt.own_votes();
                    let older = own.extract_if(|h, o| o.slot == slot && *h != hash);
                    let older = older.map(|(h, _)| h).collect();
                    let taken = false;
                    own.insert(hash, Own { slot, until, taken });
                    older
                };
                for older in replaced {
                    rt.shared.withdraw_vote(&older);
                }
                rt.shared.store().own_vote_kept(&hash);
                rt.shared.await_vote(&hash);
                Ok(if relaying {
                    rt.shared.relay_vote(vote)
                } else {
                    0
                })
            })
            .collect();
        rt.votes_kept.store(true, Ordering::SeqCst);
        (rt.shared.on_change)();
        sent
    }

    /// Writes the rows of `votes` over those they replace, all or none. For
    /// each its deadline, or why it has none.
    async fn keep(
        &self,
        wallet: Option<WalletId>,
        votes: &[GovernanceVote],
    ) -> Result<Vec<Result<u32, &'static str>>, EngineError> {
        let height = (self.heights().map(|(_, now)| now))
            .or_else(|| self.0.tip().ok().map(|t| t.height))
            .ok_or_else(|| EngineError::Internal("no tip is known".into()))?;
        let until = deadline(&self.0.params(), height);
        let owner = wallet.map_or_else(|| NO_WALLET.to_owned(), |w| w.to_string());
        let scope = dw_appdb::local_scope(&owner);
        let rows = (votes.iter())
            .map(|vote| {
                let kept = Kept {
                    vote: hex::encode(vote.encode()),
                    until,
                    state: State::Waiting,
                };
                let row = serde_json::to_string(&kept);
                Ok((slot(vote), vote.time, key(&vote.hash()), row?))
            })
            .collect::<Result<Vec<_>, serde_json::Error>>()
            .map_err(|e| EngineError::Internal(e.to_string()))?;
        (self.0.session)
            .appdb_op(move |db| {
                let mut before: HashMap<Slot, Vec<(String, String, i64)>> = HashMap::new();
                for (owner, key, row) in db.local_settings_with_prefix(PREFIX)? {
                    if let Some((kept, old)) = read(&row) {
                        // One not sent stands in the way of none.
                        let time = match kept.state {
                            State::Missed => i64::MIN,
                            _ => old.time,
                        };
                        let at = (dw_appdb::local_scope(&owner), key, time);
                        before.entry(slot(&old)).or_default().push(at);
                    }
                }
                let mut writes: Vec<(&str, &str, Option<&str>)> = Vec::new();
                let mut kept = Vec::new();
                for (slot, time, key, row) in &rows {
                    let older = before.get(slot).map_or(&[][..], Vec::as_slice);
                    if older.iter().any(|(_, k, at)| k != key && at > time) {
                        kept.push(Err("obsolete"));
                        continue;
                    }
                    writes.extend(older.iter().map(|(s, k, _)| (s.as_str(), k.as_str(), None)));
                    writes.push((&scope, key, Some(row)));
                    kept.push(Ok(until));
                }
                db.set_scoped_settings_durable(&writes)?;
                Ok(kept)
            })
            .await
    }

    /// The votes on `proposal` the wallets cast that are not sent, by the
    /// collateral of their masternode: the vote, and whether it was dropped.
    pub(super) async fn unsent(
        &self,
        proposal: &[u8; 32],
    ) -> Result<HashMap<OutPoint, (GovernanceVote, bool)>, EngineError> {
        let rows = (self.0.session)
            .appdb_op(|db| db.local_settings_with_prefix(PREFIX))
            .await?;
        let shared = &self.0.session.governance.shared;
        let tip = self.heights().map(|(tip, _)| tip);
        let gone = |kept: &Kept| tip.is_some_and(|tip| tip >= self.forgotten_at(kept));
        Ok((rows.iter())
            .filter_map(|(_, _, row)| read(row))
            .filter(|(_, vote)| vote.parent_hash == *proposal)
            .filter_map(|(kept, vote)| match kept.state {
                State::Waiting if shared.vote_fetched(&vote.hash()) => None,
                State::Waiting if self.on_network(&vote.hash()) => None,
                State::Waiting => Some((vote.masternode_outpoint, (vote, false))),
                State::Sent { .. } => None,
                State::Missed if gone(&kept) => None,
                State::Missed => Some((vote.masternode_outpoint, (vote, true))),
            })
            .collect())
    }

    /// Settles the kept votes that are done with and has the others announced
    /// while they can be (module doc).
    pub(super) async fn resend(&self) {
        let Ok(rt) = self.0.runtime() else { return };
        self.stop_overdue();
        // Cleared before the read: a vote kept meanwhile sets it again.
        if !rt.votes_kept.swap(false, Ordering::SeqCst) {
            return;
        }
        let _turn = rt.kept_turn.lock().await;
        let rows = match (self.0.session)
            .appdb_op(|db| db.local_settings_with_prefix(PREFIX))
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the kept votes");
                rt.votes_kept.store(true, Ordering::SeqCst);
                return;
            }
        };
        // One whose row went with its wallet is not sent.
        let ownerless: Vec<_> = (rt.own_votes())
            .extract_if(|hash, own| !own.taken && !rows.iter().any(|(_, k, _)| *k == key(hash)))
            .map(|(hash, own)| (hash, own.slot.1))
            .collect();
        for (hash, proposal) in ownerless {
            rt.shared.withdraw_vote(&hash);
            rt.shared.store().drop_vote(&proposal, &hash);
        }
        let mut writes: Vec<(String, String, Option<String>)> = Vec::new();
        for (owner, key, row) in rows {
            let scope = dw_appdb::local_scope(&owner);
            let Some((kept, vote)) = read(&row) else {
                tracing::warn!("a kept vote is unreadable and dropped");
                writes.push((scope, key, None));
                continue;
            };
            let state = match self.next(&kept, &vote) {
                Next::Keep => continue,
                Next::Wait => {
                    rt.votes_kept.store(true, Ordering::SeqCst);
                    continue;
                }
                Next::Drop => None,
                Next::Now(state) => serde_json::to_string(&Kept { state, ..kept }).ok(),
            };
            writes.push((scope, key, state));
        }
        if writes.is_empty() {
            return;
        }
        let written = (self.0.session)
            .appdb_op(move |db| {
                let writes: Vec<_> = (writes.iter())
                    .map(|(scope, key, row)| (scope.as_str(), key.as_str(), row.as_deref()))
                    .collect();
                db.set_scoped_settings_durable(&writes)
            })
            .await;
        if let Err(e) = written {
            tracing::warn!(error = %e, "could not settle the kept votes");
            rt.votes_kept.store(true, Ordering::SeqCst);
        }
        (rt.shared.on_change)();
    }

    /// Stops announcing the votes a peer took once their deadline passed; one
    /// no peer took is settled with its row.
    fn stop_overdue(&self) {
        let rt = &self.0.session.governance;
        let Some((_, height)) = self.heights().filter(|_| !rt.own_votes().is_empty()) else {
            return;
        };
        let overdue: Vec<_> = (rt.own_votes())
            .extract_if(|_, own| own.taken && height >= own.until)
            .map(|(hash, _)| hash)
            .collect();
        for hash in overdue {
            rt.shared.withdraw_vote(&hash);
        }
    }

    /// Whether the store has the vote `hash` from the network, not from this
    /// process.
    fn on_network(&self, hash: &[u8; 32]) -> bool {
        let rt = &self.0.session.governance;
        !rt.own_votes().contains_key(hash) && rt.shared.store().has_vote(hash)
    }

    /// The height a missed vote is no longer told of.
    fn forgotten_at(&self, kept: &Kept) -> u32 {
        (kept.until).saturating_add(self.0.params().superblock_cycle)
    }

    fn next(&self, kept: &Kept, vote: &GovernanceVote) -> Next {
        let rt = &self.0.session.governance;
        let hash = vote.hash();
        let heights = self.heights();
        match kept.state {
            State::Waiting => self.next_of_waiting(kept.until, vote),
            State::Sent { at } if now() - at >= VOTE_UPDATE_MIN_SECS as i64 => Next::Drop,
            State::Sent { at } => {
                rt.shared.store().own_vote_taken(&hash, at);
                Next::Keep
            }
            State::Missed => match heights {
                Some((tip, _)) if tip >= self.forgotten_at(kept) => Next::Drop,
                Some(_) => Next::Keep,
                None => Next::Wait,
            },
        }
    }

    /// Queues the waiting `vote` while a peer is there to take it and the
    /// chain is before `until`; settles it once a peer has it, at `until`, or
    /// when the store refuses it for good.
    fn next_of_waiting(&self, until: u32, vote: &GovernanceVote) -> Next {
        let rt = &self.0.session.governance;
        let hash = vote.hash();
        rt.shared.await_vote(&hash);
        let taken = || {
            let at = now();
            if let Some(own) = rt.own_votes().get_mut(&hash) {
                own.taken = true;
            }
            rt.shared.store().own_vote_taken(&hash, at);
            match at - vote.time > WAITED {
                true => Next::Now(State::Sent { at }),
                false => Next::Drop,
            }
        };
        let missed = || {
            rt.shared.withdraw_vote(&hash);
            rt.own_votes().remove(&hash);
            rt.shared.store().drop_vote(&vote.parent_hash, &hash);
            Next::Now(State::Missed)
        };
        let heights = self.heights();
        let over = heights.is_some_and(|(tip, _)| tip >= until);
        let sendable = heights.is_some_and(|(_, now)| now < until) && rt.relaying();
        let taken_out = !sendable && rt.shared.withdraw_unsent(&hash);
        if !taken_out && rt.shared.vote_fetched(&hash) {
            return taken();
        }
        if over {
            // A peer may have taken it just before the last run ended: the
            // network's own votes say, once they are read.
            if rt.enabled() && rt.shared.progress().last_synced_at.is_none() {
                return Next::Wait;
            }
            if self.on_network(&hash) {
                return taken();
            }
            tracing::info!(until, "a vote no peer took is past its deadline");
            return missed();
        }
        if !sendable || rt.shared.is_queued(&hash) || !self.0.session.hub.tracker().headers_synced()
        {
            return Next::Wait;
        }
        let entered = {
            let mut store = rt.shared.store();
            if !is_proposal(&store, &vote.parent_hash) {
                return Next::Wait;
            }
            store.add_own_vote(vote.clone(), now())
        };
        match entered {
            Ok(()) => {
                let slot = slot(vote);
                let taken = false;
                rt.own_votes().insert(hash, Own { slot, until, taken });
                (rt.shared.on_change)();
            }
            Err(VoteRejection::Duplicate) if rt.own_votes().contains_key(&hash) => {}
            // The network has it: a peer took it before the last run ended.
            Err(VoteRejection::Duplicate) => return taken(),
            // It has a newer one of this masternode.
            Err(VoteRejection::Obsolete | VoteRejection::SameTimestamp) => return Next::Drop,
            Err(
                VoteRejection::Ignored
                | VoteRejection::Malformed
                | VoteRejection::BadSignature
                | VoteRejection::WrongVotingKey,
            ) => return missed(),
            // Its masternode list is not there yet, or it may pass later.
            Err(_) => return Next::Wait,
        }
        rt.shared.relay_vote(vote);
        rt.shared.await_vote(&hash);
        Next::Wait
    }
}

#[cfg(test)]
mod tests {
    use dashcore::Network;
    use dw_governance::params::governance_params;

    use super::*;

    #[test]
    fn a_vote_is_for_the_next_deadline_after_it_was_cast() {
        let p = governance_params(Network::Mainnet);
        let (_, next) = clock::nearest_superblocks(&p, 2_600_000);
        let cutoff = next - p.maturity_window;
        assert_eq!(deadline(&p, cutoff - 1), cutoff);
        assert_eq!(deadline(&p, cutoff), cutoff + p.superblock_cycle);
        assert_eq!(deadline(&p, next - 1), cutoff + p.superblock_cycle);
        assert_eq!(deadline(&p, next), cutoff + p.superblock_cycle);
    }
}
