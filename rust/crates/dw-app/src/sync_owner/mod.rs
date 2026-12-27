//! Whether the window's network syncs, decided in one place: a launch, the
//! user, an answer to "Wait for Wi-Fi?", a reset of the chain data and the
//! phone's connection only say what they want. One worker compares that with
//! what runs, and alone starts and stops the sync ([`rules`]).
//!
//! What is wanted lies under a plain lock, never held over an `await` or over
//! a file's write. Every change has a number, so a caller can wait for the
//! worker to have done what it asked, and the page can tell which of two
//! states is the newer one.

mod answers;
mod rules;
mod session;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tauri::{AppHandle, Manager as _, Runtime};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

use crate::bridge::{AppEvent, NoticeCodeName};
use crate::error::{AppError, EngineCode, ErrorCode};
use crate::shell::ShellEvent;
use crate::state::AppState;
use answers::Answers;
use dw_engine::EngineError;
pub(crate) use rules::Choice;
use rules::{Act, Answer, Connection, Facts, Progress};
use session::Session;

type Doing<'a> = Pin<Box<dyn Future<Output = Result<(), AppError>> + Send + 'a>>;
type Holding<'a> = Pin<Box<dyn Future<Output = Result<bool, AppError>> + Send + 'a>>;

/// The sync of one open network.
pub(crate) trait Chain: Send + Sync {
    /// What it does now, read from memory; `None` once the network is closed.
    fn see(&self) -> Option<Seen>;
    fn start(&self) -> Doing<'_>;
    fn stop(&self) -> Doing<'_>;
    /// Stops it for the connection's cost, unless something is on its way that
    /// this would cut: `false` then, looked at in one step with the stop. No
    /// payment that needs the sync begins after this, until `held(false)`.
    fn hold(&self) -> Holding<'_>;
    /// Whether it is, or is about to be, off for the connection's cost: what a
    /// payment is refused with.
    fn held(&self, on: bool);
    fn reset(&self) -> Doing<'_>;
}

#[derive(Debug, Clone)]
pub(crate) struct Seen {
    /// The network's directory name.
    pub network: String,
    /// Starting or running.
    pub on: bool,
    /// Something is on its way that a stop would cut.
    pub busy: bool,
    /// The stored wallets, those not loaded too; `None`: they can't be read.
    pub wallets: Option<Vec<String>>,
    /// Every wallet's scan has reached its target.
    pub scanned: bool,
    /// The bytes left to download, once that is known.
    pub left: Option<u64>,
}

/// How often it is looked whether what holds a stop back has ended.
const BUSY_LOOK: Duration = Duration::from_secs(2);
/// The first pause after a start or a stop that failed. It doubles each time.
const RETRY: Duration = Duration::from_secs(5);
const RETRY_MOST: Duration = Duration::from_secs(300);

/// What the page shows, with the number of the change it comes from.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Shown {
    pub number: u64,
    pub network: Option<String>,
    /// The sync is off until the connection charges for nothing.
    pub waits: bool,
    /// It waits although its download had begun: Wi-Fi went away.
    pub paused: bool,
    /// It will wait, once what is on its way has ended.
    pub waits_later: bool,
}

#[derive(Default)]
struct Wanted {
    number: u64,
    network: Option<String>,
    asked: Option<bool>,
    /// The engine was not told of the stop yet. It starts a sync that failed
    /// again until then, though that is off already.
    stop_owed: bool,
    answer: Option<Answer>,
    /// The change that brought `answer`; 0: an earlier run of the app.
    answered: u64,
    /// `answer` is from an earlier run, and the wallets were not read since.
    earlier: bool,
    /// The sync has not followed `answer` yet: it is meant, whatever the looks
    /// at the connection say.
    meant: bool,
    /// The sync was seen at work on what `answer` was given for.
    at_work: bool,
    /// The change that asked for the sync last.
    asked_at: u64,
    charged_looks: Option<u8>,
    /// No wallet was stored when that was last seen.
    empty: bool,
    /// The chain data is being reset.
    resets: u32,
    /// What an answer was given for is under way ([`SyncOwner::downloading`]):
    /// it has not done its work before that has.
    holds: u32,
    /// The change the sync was last started for.
    started: u64,
    tried: Option<Tried>,
    shown: Shown,
}

struct Tried {
    number: u64,
    act: Act,
    at: Instant,
    pause: Duration,
}

impl Wanted {
    fn change(&mut self) -> u64 {
        self.number += 1;
        self.number
    }

    /// `None`: `seen` is not the network this is about.
    fn facts(&self, seen: &Seen, phone: bool) -> Option<Facts> {
        if self.network.as_ref() != Some(&seen.network) {
            return None;
        }
        let connection = match self.charged_looks {
            Some(looks) if phone => Connection::Charged(looks),
            _ => Connection::Free,
        };
        Some(Facts {
            asked: self.asked,
            // A list that can't be read says no more than the last one did.
            has_wallet: (seen.wallets.as_ref()).map_or(!self.empty, |w| !w.is_empty()),
            answer: self.answer.as_ref().map(|a| a.choice),
            answered: self.meant,
            connection,
            resetting: self.resets > 0,
            on: seen.on,
            busy: seen.busy,
        })
    }

    /// What `seen` makes of the answer, if that changes it.
    fn answer_after(&mut self, seen: &Seen) -> Option<Option<Answer>> {
        if self.network.as_ref() != Some(&seen.network) {
            return None;
        }
        if self.holds > 0 {
            return None;
        }
        let answer = self.answer.as_ref()?;
        let next = if self.earlier {
            self.earlier = seen.wallets.is_none();
            answer.clone().at_launch(seen.wallets.as_deref())
        } else {
            answer.clone().at_work(seen.wallets.as_deref())
        };
        if next != self.answer {
            return Some(next);
        }
        self.at_work |= seen.on && !seen.scanned && answer.import.is_none();
        let sync = Progress {
            began_after: self.started > self.answered || self.at_work,
            scanned: seen.on && seen.scanned,
            left: seen.left,
        };
        answer.done(sync).then_some(None)
    }

    /// Whether to do `act` now, or how long not yet: what the sync did not
    /// follow is tried again after a pause that doubles.
    fn attempt(&mut self, act: Act, now: Instant) -> Option<Duration> {
        let number = self.number;
        let before = (self.tried.as_ref())
            .filter(|t| t.number == number && t.act == act && now < t.at + RETRY_MOST * 2);
        if let Some(tried) = before
            && now < tried.at + tried.pause
        {
            return Some(tried.at + tried.pause - now);
        }
        let pause = before.map_or(RETRY, |t| (t.pause * 2).min(RETRY_MOST));
        self.tried = Some(Tried {
            number,
            act,
            at: now,
            pause,
        });
        if act == Act::Start {
            self.started = number;
        }
        None
    }
}

/// How the worker did what a change asked for.
#[derive(Clone, Default)]
struct Done {
    number: u64,
    failed: Option<AppError>,
}

type Current = Box<dyn Fn() -> Option<Arc<dyn Chain>> + Send + Sync>;

pub(crate) struct SyncOwner {
    /// Only a phone's connection charges, and only a phone tries again by
    /// itself.
    phone: bool,
    wanted: Mutex<Wanted>,
    answers: Answers,
    /// One writer at a time, taken before `wanted`.
    writing: Mutex<()>,
    wake: Notify,
    done: watch::Sender<Done>,
    /// The open network's sync; never waits for a command that opens one.
    current: Current,
    show: Box<dyn Fn(&Shown) + Send + Sync>,
}

/// Runs `task` again each time it panics, after a moment.
pub(crate) async fn for_good<T>(mut task: impl FnMut() -> T)
where
    T: Future<Output = ()> + Send + 'static,
{
    while tokio::spawn(task()).await.is_err_and(|e| e.is_panic()) {
        tracing::error!("a task that keeps the sync going panicked");
        tokio::time::sleep(RETRY).await;
    }
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The owner for `app`'s window, with its worker.
pub(crate) fn of<R: Runtime>(app: &AppHandle<R>, root: &Path) -> Arc<SyncOwner> {
    let from = app.clone();
    let current: Current = Box::new(move || {
        let state = from.try_state::<AppState>()?;
        Some(Arc::new(Session {
            session: state.session_for_lock()?,
            broadcasts: state.broadcasts(),
        }))
    });
    let to = app.clone();
    let show = Box::new(move |_: &Shown| {
        if let Some(shell) = crate::shell::shell(&to) {
            shell.send(ShellEvent::SyncWait);
        }
    });
    let owner = SyncOwner::new(cfg!(mobile), root.to_owned(), current, show);
    tauri::async_runtime::spawn(Arc::clone(&owner).work());
    owner
}

/// Something is under way that has the chain, or a part of it, downloaded
/// again, until this is let go, whatever way that is; the sync is off meanwhile
/// if that `stops` it, and goes on then as it was asked to.
struct Hold<'a> {
    owner: &'a SyncOwner,
    stops: bool,
}

impl<'a> Hold<'a> {
    fn new(owner: &'a SyncOwner, stops: bool) -> Self {
        owner.change(|w| {
            w.holds += 1;
            w.resets += u32::from(stops);
            w.tried = None;
        });
        Self { owner, stops }
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.owner.change(|w| {
            w.holds -= 1;
            if self.stops {
                w.resets -= 1;
                w.asked_at = w.number + 1;
                w.tried = None;
            }
        });
    }
}

/// Has a phone look at its connection now: what is shown of an answer, and
/// whether a start uses mobile data, hangs on it.
fn look_soon() {
    #[cfg(mobile)]
    crate::shell::mobile::look_soon();
}

impl SyncOwner {
    pub(crate) fn new(
        phone: bool,
        root: std::path::PathBuf,
        current: Current,
        show: Box<dyn Fn(&Shown) + Send + Sync>,
    ) -> Arc<Self> {
        let charged_looks = phone.then_some(1);
        Arc::new(Self {
            phone,
            wanted: Mutex::new(Wanted {
                charged_looks,
                empty: true,
                ..Wanted::default()
            }),
            answers: Answers::new(root),
            writing: Mutex::default(),
            wake: Notify::new(),
            done: watch::Sender::new(Done::default()),
            current,
            show,
        })
    }

    fn change(&self, change: impl FnOnce(&mut Wanted)) -> u64 {
        let number = {
            let mut wanted = lock(&self.wanted);
            change(&mut wanted);
            wanted.change()
        };
        self.wake.notify_one();
        number
    }

    /// Something outside may have changed: the sync ended by itself, a wallet
    /// was added.
    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    /// Another session is in its slot, or none: what was asked for before that
    /// is done only from here on.
    pub(crate) fn session_changed(&self) {
        self.change(|w| w.tried = None);
    }

    /// `network` is being opened, or its sync was asked for.
    pub(crate) fn ask(&self, network: &str) -> u64 {
        let _one = lock(&self.writing);
        let known = lock(&self.wanted).network.as_deref() == Some(network);
        let answer = (!known).then(|| self.answers.read(network)).flatten();
        let number = self.change(|w| {
            if !known {
                w.answer = answer;
                w.earlier = true;
                w.meant = false;
                w.answered = 0;
                w.started = 0;
                w.at_work = false;
            }
            w.network = Some(network.to_owned());
            w.asked = Some(true);
            w.stop_owed = false;
            w.asked_at = w.number + 1;
            w.tried = None;
        });
        look_soon();
        number
    }

    /// The user stops the sync, until it is asked for again.
    pub(crate) fn stop(&self) -> u64 {
        self.change(|w| {
            w.asked = Some(false);
            w.stop_owed = true;
        })
    }

    /// Stores the answer to "Wait for Wi-Fi?" before anything follows it;
    /// `wallets` are the stored ones, for an import about to begin. "Download
    /// now" counts for this run of the app even where it can't be stored: a
    /// phone whose storage is full must not be left waiting.
    pub(crate) fn answer(
        &self,
        network: &str,
        choice: Choice,
        wallets: Option<Vec<String>>,
    ) -> std::io::Result<u64> {
        let _one = lock(&self.writing);
        let before = self.answer_for(network);
        let answer = match wallets {
            Some(wallets) => Answer::for_import(choice, wallets, before.as_ref()),
            None => Answer::settled(choice, before),
        };
        if let Err(e) = self.answers.write(network, Some(&answer)) {
            if answer.import.is_some() || choice == Choice::Wait {
                return Err(e);
            }
            tracing::warn!(error = %e, "the answer about Wi-Fi counts until the app ends");
        }
        let number = self.change(|w| {
            if w.network.as_deref() == Some(network) {
                w.answer = Some(answer);
                w.earlier = false;
                w.meant = true;
                w.answered = w.number + 1;
                w.at_work = false;
                w.tried = None;
            }
        });
        look_soon();
        Ok(number)
    }

    fn answer_for(&self, network: &str) -> Option<Answer> {
        let wanted = lock(&self.wanted);
        if wanted.network.as_deref() == Some(network) {
            return wanted.answer.clone();
        }
        drop(wanted);
        self.answers.read(network)
    }

    /// The import the answer `number` was given for has ended. A newer answer
    /// stays as it is.
    pub(crate) fn import_ended(
        &self,
        network: &str,
        number: u64,
        failed: bool,
    ) -> std::io::Result<()> {
        let seen = (self.current)().and_then(|chain| chain.see());
        let stored = (seen.filter(|s| s.network == network)).and_then(|s| s.wallets);
        self.settle(network, |w| {
            let answer = w.answer.clone().filter(|_| w.answered == number)?;
            Some(answer.after_import(failed, stored.as_deref()))
        })
    }

    /// Puts what `to` makes of the answer in its place; `None` leaves it.
    fn settle(
        &self,
        network: &str,
        to: impl FnOnce(&mut Wanted) -> Option<Option<Answer>>,
    ) -> std::io::Result<()> {
        let _one = lock(&self.writing);
        let next = {
            let mut wanted = lock(&self.wanted);
            if wanted.network.as_deref() != Some(network) {
                return Ok(());
            }
            to(&mut wanted)
        };
        let Some(next) = next else { return Ok(()) };
        let written = self.answers.write(network, next.as_ref());
        self.change(|w| w.answer = next);
        written
    }

    /// Whether a look at the phone's connection could change anything.
    #[cfg(any(mobile, test))]
    pub(crate) fn asks_connection(&self) -> bool {
        let w = lock(&self.wanted);
        self.phone && w.asked == Some(true) && (w.answer.is_some() || w.empty)
    }

    /// What a look at the phone's connection found. `sure`: it counts by itself,
    /// as the app came back to the front or is behind it.
    #[cfg(any(mobile, test))]
    pub(crate) fn looked(&self, free: bool, sure: bool) {
        let changed = {
            let mut w = lock(&self.wanted);
            w.meant &= !free;
            let was = w.charged_looks;
            w.charged_looks = match (free, was) {
                (true, _) => None,
                (false, _) if sure => Some(rules::CHARGED_LOOKS),
                (false, looks) => Some(looks.unwrap_or(0).saturating_add(1)),
            };
            let changed = was.map(|l| l.min(rules::CHARGED_LOOKS))
                != w.charged_looks.map(|l| l.min(rules::CHARGED_LOOKS));
            if changed {
                w.change();
                w.tried = None;
            }
            changed
        };
        if changed {
            self.wake.notify_one();
        }
    }

    /// Stops the sync, resets the chain data and lets the sync go on, on every
    /// way out: an error, a page that dies.
    pub(crate) async fn reset(&self, answer: Option<Choice>) -> Result<(), AppError> {
        match (self.current)() {
            Some(chain) => self.downloading(answer, true, chain.reset()).await,
            None => Ok(()),
        }
    }

    /// Runs `work`, which has the chain, or a part of it, downloaded again for
    /// the wallets there are, with the sync off if it `stops` it. `answer`: the
    /// one given for it, stored before it begins and put back if it is refused.
    /// What counts then speaks for every wallet, from here on. A store that
    /// failed may have done so between two wallets, with a rescan of the first
    /// one on its way: "wait" stays then, as one too many costs only a wait.
    pub(crate) async fn downloading(
        &self,
        answer: Option<Choice>,
        stops: bool,
        work: impl Future<Output = Result<(), AppError>>,
    ) -> Result<(), AppError> {
        let Some(network) = (self.current)().and_then(|c| Some(c.see()?.network)) else {
            return work.await;
        };
        let hold = Hold::new(self, stops);
        let before = self.answer_for(&network);
        let given = (answer.map(|choice| self.answer(&network, choice, None)))
            .transpose()
            .map_err(EngineError::from)?;
        let done = async {
            if stops {
                self.settled(self.number()).await?;
            }
            work.await
        }
        .await;
        let counts = match &done {
            Ok(()) => true,
            Err(e) => answer == Some(Choice::Wait) && store_failed(e),
        };
        let settled = match given {
            _ if counts => self.settle(&network, |w| {
                w.answered = w.number + 1;
                w.at_work = false;
                w.answer.clone().map(|answer| Some(answer.for_all()))
            }),
            // A newer answer stays.
            Some(given) => self.settle(&network, |w| (w.answered == given).then_some(before)),
            None => Ok(()),
        };
        if let Err(e) = settled {
            tracing::warn!(error = %e, "an answer about Wi-Fi was not changed");
        }
        drop(hold);
        done?;
        // The page reads next whether the sync waits.
        if stops {
            self.settled(self.number()).await?;
        }
        Ok(())
    }

    fn number(&self) -> u64 {
        lock(&self.wanted).number
    }

    /// Waits until the worker has done what `number` asked for.
    pub(crate) async fn settled(&self, number: u64) -> Result<(), AppError> {
        let mut done = self.done.subscribe();
        match done.wait_for(|d| d.number >= number).await {
            Ok(done) => done.failed.clone().map_or(Ok(()), Err),
            // The worker went with the app.
            Err(_) => Ok(()),
        }
    }

    /// [`Self::settled`] for an open, whose session is in its slot by now: the
    /// sync is starting when it returns, unless that takes long.
    pub(crate) async fn settled_soon(&self) {
        let settled = self.settled(self.number());
        let _ = tokio::time::timeout(Duration::from_secs(1), settled).await;
    }

    /// The engine's events that may change what is wanted. Called on its event
    /// thread.
    pub(crate) fn hear(&self, event: &AppEvent) {
        let wakes = match event {
            AppEvent::WalletCreated { .. }
            | AppEvent::WalletRemoved { .. }
            | AppEvent::SpvStateChanged { .. } => true,
            AppEvent::Notice { code, .. } => *code == NoticeCodeName::SpvError,
            // Up to four a second: only an answer ends with the scan.
            AppEvent::Sync { .. } => lock(&self.wanted).answer.is_some(),
            _ => false,
        };
        if wakes {
            self.wake();
        }
    }

    pub(crate) fn shown(&self) -> Shown {
        lock(&self.wanted).shown.clone()
    }

    /// The worker. There is one, for as long as the app runs: one that panics is
    /// followed by the next.
    pub(crate) async fn work(self: Arc<Self>) {
        for_good(|| Arc::clone(&self).follow()).await;
    }

    async fn follow(self: Arc<Self>) {
        loop {
            match self.compare().await {
                Some(pause) => {
                    let _ = tokio::time::timeout(pause, self.wake.notified()).await;
                }
                None => self.wake.notified().await,
            }
        }
    }

    /// The engine was told of the stop that change `number` found asked for.
    fn stopped(&self, number: u64) {
        let mut w = lock(&self.wanted);
        w.stop_owed &= w.number != number;
    }

    /// The first result of a change is the one its caller hears.
    fn finish(&self, number: u64, failed: Option<AppError>) {
        self.done.send_if_modified(|done| {
            let new = done.number < number;
            if new {
                *done = Done { number, failed };
            }
            new
        });
    }

    /// Starts and stops until what runs is what is wanted; the time after
    /// which to look again by itself.
    async fn compare(&self) -> Option<Duration> {
        loop {
            // Before the session: one that comes in between is a change of its own.
            let number = self.number();
            let chain = (self.current)();
            let seen = chain.as_deref().and_then(Chain::see);
            if let Some(seen) = &seen {
                self.look_at_the_answer(seen);
            }
            let act = self.next(number, seen.as_ref());
            // Let go only once a start is through: a payment is told of the wait
            // until then, not of a sync that stopped.
            if let (Some(chain), Some(_)) = (&chain, &seen)
                && !matches!(act, Some(Next::Again | Next::Start))
            {
                let shown = self.shown();
                chain.held(shown.waits || shown.waits_later);
            }
            let (chain, act) = match (chain, act) {
                (_, Some(Next::Again)) => continue,
                (Some(chain), Some(act)) => (chain, act),
                _ => {
                    self.finish(number, None);
                    return None;
                }
            };
            let result = match act {
                Next::Again => continue,
                Next::Later(pause) => {
                    self.finish(number, None);
                    return Some(pause);
                }
                Next::Start => {
                    let started = chain.start().await;
                    chain.held(false);
                    started
                }
                Next::Stop => {
                    let stopped = chain.stop().await;
                    // Told, also where something else did not end in time.
                    self.stopped(number);
                    stopped
                }
                Next::Hold { expected } => match chain.hold().await {
                    Ok(stopped) if stopped != expected => {
                        // It began since the look: say so.
                        lock(&self.wanted).tried = None;
                        continue;
                    }
                    Ok(true) => Ok(()),
                    Ok(false) => {
                        self.finish(number, None);
                        return Some(BUSY_LOOK);
                    }
                    Err(e) => Err(e),
                },
            };
            if let Err(e) = &result {
                tracing::warn!(code = e.code_str(), "the sync did not follow");
            }
            self.finish(number, result.err());
        }
    }

    /// What to do next, and what is shown meanwhile.
    fn next(&self, number: u64, seen: Option<&Seen>) -> Option<Next> {
        let mut w = lock(&self.wanted);
        if w.number != number {
            return Some(Next::Again);
        }
        let facts = seen.and_then(|s| w.facts(s, self.phone));
        w.empty = facts.is_none_or(|f| !f.has_wallet);
        let owed = facts.filter(|_| w.stop_owed).map(|_| Act::Stop);
        let act = facts.and_then(|f| f.act()).or(owed);
        // "Wait" is followed once the sync is off; one that runs on may do so on
        // a look at the connection from before the answer ([`Self::looked`]).
        let followed = |f: Facts| act.is_none() && f.on == (f.answer == Some(Choice::Now));
        w.meant &= !facts.is_some_and(followed);
        let waits = facts.is_some_and(|f| f.waits());
        let shown = Shown {
            number,
            network: w.network.clone(),
            waits,
            paused: waits && w.started > w.answered,
            waits_later: act == Some(Act::HoldLater),
        };
        // What an answer was given for begins first: a rescan needs the sync on.
        let begins = w.holds > w.resets;
        let act = act.filter(|act| !begins || !matches!(act, Act::Hold | Act::HoldLater));
        // A computer starts the sync once for each time it was asked to.
        let act = act.filter(|act| *act != Act::Start || self.phone || w.started < w.asked_at);
        let next = act.map(|act| match act {
            // Asked for all the same: nothing else begins meanwhile.
            Act::HoldLater => Next::Hold { expected: false },
            _ => match (w.attempt(act, Instant::now()), act) {
                (Some(pause), _) => Next::Later(pause),
                (None, Act::Start) => Next::Start,
                (None, Act::Hold) => Next::Hold { expected: true },
                (None, _) => Next::Stop,
            },
        });
        let new = {
            let (a, b) = (&shown, &w.shown);
            (&a.network, a.waits, a.paused, a.waits_later)
                != (&b.network, b.waits, b.paused, b.waits_later)
        };
        w.shown = shown.clone();
        drop(w);
        if new {
            (self.show)(&shown);
        }
        next
    }

    /// An import that ended settles its answer, and one whose download is
    /// through has done its work.
    fn look_at_the_answer(&self, seen: &Seen) {
        let looked = self.settle(&seen.network, |w| w.answer_after(seen));
        if let Err(e) = looked {
            tracing::warn!(error = %e, "an answer about Wi-Fi was not changed");
        }
    }
}

/// Not a refusal, which comes before anything is changed.
fn store_failed(e: &AppError) -> bool {
    use EngineCode::{Internal, Io, Storage};
    matches!(e.code, ErrorCode::Engine(Storage | Io | Internal))
}

enum Next {
    /// Something changed since `seen` was read.
    Again,
    Start,
    Stop,
    /// A stop for the connection's cost; whether it is `expected` to stop now.
    Hold {
        expected: bool,
    },
    /// Look again after this long.
    Later(Duration),
}

#[cfg(test)]
mod tests;
