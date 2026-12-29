//! What the owner of the sync decides, without the engine, a file or a clock:
//! whether the sync runs, when an answer to "Wait for Wi-Fi?" has done its
//! work, and what is shown.

use serde::{Deserialize, Serialize};

/// A download this small is not asked about, and holds no sync back (the
/// renderer's `LARGE_DOWNLOAD`).
pub(crate) const SMALL_DOWNLOAD: u64 = 100_000_000;

/// How many looks in a row must find that the connection charges before a
/// running sync stops: a phone changes networks for a moment all the time.
pub(crate) const CHARGED_LOOKS: u8 = 3;

/// The answer to "Wait for Wi-Fi?". It counts until the download it was given
/// for is through ([`Answer::done`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Answer {
    pub choice: Choice,
    /// The wallets that were stored before and that nobody was asked about: it
    /// goes with the last wallet that is not among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_for: Vec<String>,
    /// Given for an import that has not succeeded yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import: Option<OpenImport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Choice {
    Wait,
    Now,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OpenImport {
    /// The wallets that were stored when the answer was given.
    wallets: Vec<String>,
    /// The answer this one took the place of: another wallet may still wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaced: Option<Box<Answer>>,
}

impl OpenImport {
    fn added(&self, stored: &[String]) -> bool {
        stored.iter().any(|w| !self.wallets.contains(w))
    }
}

/// How far the sync is, as far as an answer cares.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Progress {
    /// This run of the sync began after the answer was given.
    pub began_after: bool,
    /// Every wallet's own scan has reached its target.
    pub scanned: bool,
    /// What is left to download, in bytes, once that is known.
    pub left: Option<u64>,
}

impl Answer {
    /// The answer for an import that is about to begin, with `wallets` stored.
    pub(crate) fn for_import(choice: Choice, wallets: Vec<String>, before: Option<&Self>) -> Self {
        // An import that never ended leaves what it had replaced.
        let replaced = before.and_then(|b| match &b.import {
            Some(open) => open.replaced.clone(),
            None => Some(Box::new(b.clone())),
        });
        Self {
            choice,
            not_for: Vec::new(),
            import: Some(OpenImport { wallets, replaced }),
        }
    }

    /// An answer without an import, for the wallets of the one `before` it.
    pub(crate) fn settled(choice: Choice, before: Option<Self>) -> Self {
        Self {
            choice,
            not_for: before.map(|b| b.not_for).unwrap_or_default(),
            import: None,
        }
    }

    /// The import succeeded, with `stored` wallets since (`None`: they could not
    /// be read), or, `failed`, ended without one. One that succeeded speaks for
    /// the wallets of the answer it replaced, too, and one that added none for
    /// all of them: keys for a wallet that was there have it scanned again.
    pub(crate) fn after_import(self, failed: bool, stored: Option<&[String]>) -> Option<Self> {
        let Some(open) = self.import else {
            return Some(self);
        };
        if failed {
            return open.replaced.map(|replaced| *replaced);
        }
        let added = stored.is_some_and(|w| open.added(w));
        let not_for = match open.replaced {
            _ if !added => Vec::new(),
            Some(replaced) => replaced.not_for,
            None => open.wallets,
        };
        Some(Self {
            choice: self.choice,
            not_for,
            import: None,
        })
    }

    /// At the first look at the wallets after a launch (`None`: they could not
    /// be read). An import that was open when the app ended may have added keys
    /// to a wallet that was there. If it added no wallet, "wait" stays, and
    /// "now" goes: nobody can say that it was used.
    pub(crate) fn at_launch(self, stored: Option<&[String]>) -> Option<Self> {
        let Some(wallets) = stored else {
            return Some(self);
        };
        match &self.import {
            Some(open) => {
                let failed = !open.added(wallets) && self.choice == Choice::Now;
                self.after_import(failed, stored)?.still_needed(wallets)
            }
            None => self.still_needed(wallets),
        }
    }

    /// While the app runs. An import under way says itself how it ended, as a
    /// file may hold several wallets; one that can't any more is settled at the
    /// next launch.
    pub(crate) fn at_work(self, stored: Option<&[String]>) -> Option<Self> {
        match stored {
            Some(wallets) if self.import.is_none() => self.still_needed(wallets),
            _ => Some(self),
        }
    }

    /// The chain is downloaded again: it speaks for every wallet.
    pub(crate) fn for_all(mut self) -> Self {
        if self.import.is_none() {
            self.not_for.clear();
        }
        self
    }

    /// Nothing is left to download for without any of its wallets.
    fn still_needed(self, stored: &[String]) -> Option<Self> {
        let needed = stored.iter().any(|w| !self.not_for.contains(w));
        needed.then_some(self)
    }

    /// Its download is through, or so little is left that nobody would be
    /// asked about it.
    pub(crate) fn done(&self, sync: Progress) -> bool {
        let little = sync.left.is_some_and(|left| left < SMALL_DOWNLOAD);
        self.import.is_none() && sync.began_after && (sync.scanned || little)
    }
}

/// What the connection costs, by the looks at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Connection {
    /// It charges for nothing. A computer's always counts as that.
    Free,
    /// It may charge, or there is none, or nobody can say: for this many looks.
    Charged(u8),
}

/// All that decides whether the sync runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Facts {
    /// Whether the sync was asked to run (a launch on a network that was
    /// chosen, or the user), or to stop. `None`: nobody asked for anything.
    pub asked: Option<bool>,
    pub has_wallet: bool,
    pub answer: Option<Choice>,
    /// The answer came after the sync was last started.
    pub answered: bool,
    pub connection: Connection,
    /// The chain data is being reset.
    pub resetting: bool,
    /// The sync is starting or running.
    pub on: bool,
    /// Something is on its way that a stop would cut.
    pub busy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Start,
    Stop,
    /// A stop for the connection's cost.
    Hold,
    /// The same, once nothing is on its way.
    HoldLater,
}

impl Facts {
    /// Why the sync does not run, if it is the connection's cost.
    fn held(&self) -> bool {
        let free = self.connection == Connection::Free;
        match self.answer {
            Some(Choice::Now) => false,
            Some(Choice::Wait) => !free,
            // Nobody was asked yet, and the chain is hundreds of megabytes.
            None => !self.has_wallet && !free,
        }
    }

    pub(crate) fn act(&self) -> Option<Act> {
        let asked = self.asked?;
        let wanted = asked && !self.resetting && !self.held();
        if wanted == self.on {
            return None;
        }
        if wanted {
            return Some(Act::Start);
        }
        // The user means these, whatever is on its way.
        if self.resetting || !asked {
            return Some(Act::Stop);
        }
        // Wi-Fi may be gone for a moment only.
        let sure = self.answered
            || matches!(self.connection, Connection::Charged(looks) if looks >= CHARGED_LOOKS);
        match (sure, self.busy) {
            (false, _) => None,
            (true, true) => Some(Act::HoldLater),
            (true, false) => Some(Act::Hold),
        }
    }

    /// What Home, Repair and a payment say: the sync is off, or about to be,
    /// and stays so until the connection is free. Not that there is an answer.
    pub(crate) fn waits(&self) -> bool {
        let off = !self.on || self.act() == Some(Act::Hold);
        self.asked == Some(true) && off && !self.resetting && self.held()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Facts = Facts {
        asked: Some(true),
        has_wallet: true,
        answer: None,
        answered: false,
        connection: Connection::Free,
        resetting: false,
        on: true,
        busy: false,
    };
    const OFF: Facts = Facts { on: false, ..ON };
    const CHARGED: Connection = Connection::Charged(CHARGED_LOOKS);

    fn wallets(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn waiting_holds_the_sync_only_while_the_connection_charges() {
        let wait = Some(Choice::Wait);
        let off = Facts {
            answer: wait,
            connection: CHARGED,
            ..OFF
        };
        assert_eq!(off.act(), None);
        assert!(off.waits());
        let free = Facts {
            connection: Connection::Free,
            ..off
        };
        assert_eq!(free.act(), Some(Act::Start));
        // An answer alone is no wait: the download runs on Wi-Fi.
        let running = Facts { on: true, ..free };
        assert_eq!(running.act(), None);
        assert!(!running.waits());
        let now = Facts {
            answer: Some(Choice::Now),
            ..off
        };
        assert_eq!(now.act(), Some(Act::Start));
        assert!(!now.waits());
    }

    #[test]
    fn wifi_that_goes_for_a_moment_stops_nothing() {
        let after = |looks| Facts {
            answer: Some(Choice::Wait),
            connection: Connection::Charged(looks),
            ..ON
        };
        assert_eq!(after(CHARGED_LOOKS - 1).act(), None);
        assert_eq!(after(CHARGED_LOOKS).act(), Some(Act::Hold));
        // The user just asked for it.
        let answered = Facts {
            answered: true,
            ..after(1)
        };
        assert_eq!(answered.act(), Some(Act::Hold));
        // "Download now" goes on without Wi-Fi.
        let now = Facts {
            answer: Some(Choice::Now),
            ..after(CHARGED_LOOKS)
        };
        assert_eq!(now.act(), None);
    }

    #[test]
    fn nothing_on_its_way_is_cut() {
        let gone = Facts {
            answer: Some(Choice::Wait),
            connection: CHARGED,
            busy: true,
            ..ON
        };
        assert_eq!(gone.act(), Some(Act::HoldLater));
        assert!(!gone.waits(), "it still runs");
        let done = Facts {
            busy: false,
            ..gone
        };
        assert_eq!(done.act(), Some(Act::Hold));
    }

    #[test]
    fn what_the_user_stops_stops_at_once() {
        let stopped = Facts {
            asked: Some(false),
            busy: true,
            ..ON
        };
        assert_eq!(stopped.act(), Some(Act::Stop));
        assert_eq!(
            Facts {
                on: false,
                ..stopped
            }
            .act(),
            None
        );
        assert!(!stopped.waits());
    }

    #[test]
    fn a_reset_stops_the_sync_and_nothing_starts_in_it() {
        let reset = Facts {
            resetting: true,
            busy: true,
            ..ON
        };
        assert_eq!(reset.act(), Some(Act::Stop));
        let stopped = Facts { on: false, ..reset };
        assert_eq!(stopped.act(), None);
        assert!(!stopped.waits());
        assert_eq!(OFF.act(), Some(Act::Start), "and after it");
    }

    #[test]
    fn before_there_is_a_wallet_only_a_free_connection_syncs() {
        let first = Facts {
            has_wallet: false,
            connection: Connection::Charged(1),
            ..OFF
        };
        assert_eq!(first.act(), None);
        let free = Facts {
            connection: Connection::Free,
            ..first
        };
        assert_eq!(free.act(), Some(Act::Start));
        let wallet = Facts {
            has_wallet: true,
            ..first
        };
        assert_eq!(wallet.act(), Some(Act::Start), "nobody asked to wait");
    }

    #[test]
    fn a_network_that_does_not_sync_is_left_alone() {
        for on in [true, false] {
            let facts = Facts {
                asked: None,
                answer: Some(Choice::Wait),
                connection: CHARGED,
                on,
                ..ON
            };
            assert_eq!(facts.act(), None);
            assert!(!facts.waits());
        }
    }

    #[test]
    fn an_answer_is_done_with_the_download_it_was_given_for() {
        let through = Progress {
            began_after: true,
            scanned: true,
            left: Some(0),
        };
        let answer = Answer::settled(Choice::Wait, None);
        assert!(answer.done(through));
        // An earlier wallet is caught up, the import has not even begun.
        let open = Answer::for_import(Choice::Wait, wallets(&["a"]), None);
        assert!(!open.done(through));
        let earlier = Progress {
            began_after: false,
            ..through
        };
        assert!(!answer.done(earlier));
        let left = |bytes| Progress {
            scanned: false,
            left: bytes,
            ..through
        };
        assert!(!answer.done(left(None)));
        assert!(!answer.done(left(Some(SMALL_DOWNLOAD))));
        assert!(answer.done(left(Some(SMALL_DOWNLOAD - 1))));
    }

    #[test]
    fn a_failed_import_gives_back_the_answer_before_it() {
        let earlier = Answer::settled(Choice::Wait, None);
        let now = Answer::for_import(Choice::Now, wallets(&["a"]), Some(&earlier));
        let stored = wallets(&["a", "b"]);
        let ended = |a: &Answer, failed| a.clone().after_import(failed, Some(&stored));
        assert_eq!(ended(&now, true), Some(earlier.clone()));
        assert_eq!(ended(&now, false), Some(Answer::settled(Choice::Now, None)));
        // Tried again after one that never ended.
        let again = Answer::for_import(Choice::Now, wallets(&["a"]), Some(&now));
        assert_eq!(ended(&again, true), Some(earlier));
        let first = Answer::for_import(Choice::Wait, wallets(&[]), None);
        assert_eq!(ended(&first, true), None);
    }

    /// Keys for a wallet that is there have it scanned again, and add none.
    #[test]
    fn an_import_into_a_wallet_that_is_there_speaks_for_all() {
        let stored = wallets(&["a"]);
        for choice in [Choice::Wait, Choice::Now] {
            let open = Answer::for_import(choice, stored.clone(), None);
            for seen in [Some(&stored[..]), None] {
                let given = open.clone().after_import(false, seen).unwrap();
                assert_eq!(given, Answer::settled(choice, None));
                assert_eq!(given.clone().at_work(Some(&stored)), Some(given));
            }
        }
    }

    #[test]
    fn a_launch_settles_an_import_that_was_cut() {
        let earlier = Answer::settled(Choice::Wait, None);
        let cut = Answer::for_import(Choice::Now, wallets(&["a"]), Some(&earlier));
        let at = |ids: &[&str]| cut.clone().at_launch(Some(&wallets(ids)));
        assert_eq!(at(&["a"]), Some(earlier));
        let both = Answer::settled(Choice::Now, None);
        assert_eq!(at(&["a", "b"]), Some(both.clone()));
        // It speaks for a too, whose own answer it took the place of.
        assert_eq!(both.clone().at_work(Some(&wallets(&["a"]))), Some(both));
        assert_eq!(at(&[]), None, "nothing to download for");
        assert_eq!(cut.clone().at_launch(None), Some(cut.clone()), "not known");
        // It may have added keys to a: "wait" costs only a wait.
        let wait = Answer::for_import(Choice::Wait, wallets(&["a"]), None);
        let kept = wait.clone().at_launch(Some(&wallets(&["a"])));
        assert_eq!(kept, Some(Answer::settled(Choice::Wait, None)));
        assert_eq!(wait.at_launch(Some(&[])), None);
        // One given for a reset, or whose import succeeded, stays.
        let settled = Answer::settled(Choice::Wait, None);
        let same = settled.clone().at_launch(Some(&wallets(&["a"])));
        assert_eq!(same, Some(settled));
    }

    #[test]
    fn an_answer_goes_with_the_wallets_it_was_given_for() {
        let open = Answer::for_import(Choice::Wait, wallets(&["a"]), None);
        // A file with two wallets, whose first one is seen before the second.
        assert_eq!(
            open.clone().at_work(Some(&wallets(&["a", "b"]))),
            Some(open.clone())
        );
        let given = (open.after_import(false, Some(&wallets(&["a", "b"])))).unwrap();
        for stored in [&["a", "b", "c"][..], &["a", "c"], &["b"]] {
            let same = given.clone().at_work(Some(&wallets(stored)));
            assert_eq!(same, Some(given.clone()), "{stored:?}");
        }
        // Nobody was asked about a.
        assert_eq!(given.clone().at_work(Some(&wallets(&["a"]))), None);
        assert_eq!(given.at_launch(Some(&wallets(&["a"]))), None);
    }

    #[test]
    fn an_answer_survives_its_file() {
        let earlier = Answer::settled(Choice::Wait, None);
        let open = Answer::for_import(Choice::Now, wallets(&["a"]), Some(&earlier));
        for answer in [earlier, open] {
            let text = serde_json::to_string(&answer).unwrap();
            assert_eq!(serde_json::from_str::<Answer>(&text).unwrap(), answer);
        }
    }
}
