use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

use dw_hw::{Error, Prompt, Reply};
use zeroize::Zeroizing;

use crate::NetworkSession;

struct Pending {
    id: String,
    kind: Prompt,
    sender: mpsc::SyncSender<Reply>,
}

#[derive(Default)]
pub(crate) struct Prompts(Mutex<Weak<Operation>>);

pub(crate) struct Operation {
    id: String,
    cancelled: AtomicBool,
    pending: Mutex<Option<Pending>>,
}

impl Prompts {
    pub(crate) fn start(&self, id: String) -> Result<Arc<Operation>, Error> {
        let mut active = self.0.lock().unwrap();
        if active.upgrade().is_some() {
            return Err(Error::Busy);
        }
        let operation = Arc::new(Operation {
            id,
            cancelled: AtomicBool::new(false),
            pending: Mutex::new(None),
        });
        *active = Arc::downgrade(&operation);
        Ok(operation)
    }

    fn get(&self, id: &str) -> Option<Arc<Operation>> {
        self.0.lock().unwrap().upgrade().filter(|op| op.id == id)
    }

    fn cancel(&self, id: &str) -> bool {
        let Some(op) = self.get(id) else {
            return false;
        };
        let mut pending = op.pending.lock().unwrap();
        op.cancelled.store(true, Ordering::Release);
        pending.take();
        true
    }

    fn current(&self, operation: &str) -> Option<(String, Prompt)> {
        self.get(operation)?
            .pending
            .lock()
            .unwrap()
            .as_ref()
            .map(|pending| (pending.id.clone(), pending.kind.clone()))
    }

    fn respond(&self, operation: &str, id: &str, reply: Option<Reply>) -> bool {
        let Some(op) = self.get(operation) else {
            return false;
        };
        let Some(pending) = op
            .pending
            .lock()
            .unwrap()
            .take_if(|pending| pending.id == id)
        else {
            return false;
        };
        reply.is_none_or(|value| pending.sender.send(value).is_ok())
    }
}

impl Operation {
    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub(crate) fn check_active(&self) -> Result<(), Error> {
        if self.cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    pub(crate) fn ask(
        &self,
        kind: Prompt,
        deadline: Instant,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Reply, Error> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let id = hex::encode(rand::random::<[u8; 16]>());
        {
            let mut slot = self.pending.lock().unwrap();
            self.check_active()?;
            if slot.is_some() {
                return Err(Error::Busy);
            }
            *slot = Some(Pending {
                id: id.clone(),
                kind,
                sender,
            });
        }
        let result = loop {
            if cancelled() {
                break Err(Error::Cancelled);
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break Err(Error::Transport);
            };
            match receiver.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(reply) if !cancelled() => break Ok(reply),
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => break Err(Error::Cancelled),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            }
        };
        self.pending
            .lock()
            .unwrap()
            .take_if(|pending| pending.id == id);
        result
    }
}

impl NetworkSession {
    pub fn trezor_cancel(&self, operation: &str) -> bool {
        self.trezor_prompts.cancel(operation)
    }

    pub fn trezor_prompt(&self, operation: &str) -> Option<(String, Prompt)> {
        self.trezor_prompts.current(operation)
    }

    pub fn trezor_reply(
        &self,
        operation: &str,
        id: &str,
        answer: Option<Zeroizing<String>>,
        confirmation: Option<Zeroizing<String>>,
    ) -> bool {
        self.trezor_prompts.respond(
            operation,
            id,
            answer.map(|answer| Reply {
                answer,
                confirmation,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn trezor_pending_reply_is_scoped_single_use_and_cleared_on_lock() {
        let prompts = Prompts::default();
        let operation = prompts.start("active".into()).unwrap();
        let locked = AtomicBool::new(false);
        let deadline = Instant::now() + Duration::from_secs(10);
        let wait = || loop {
            if let Some((id, kind)) = prompts.current("active") {
                assert_eq!(kind, Prompt::Pin);
                break id;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        };
        let ask = || operation.ask(Prompt::Pin, deadline, &|| locked.load(Ordering::SeqCst));
        thread::scope(|scope| {
            let first = scope.spawn(ask);
            let id = wait();
            assert!(prompts.current("stale").is_none());
            assert!(!prompts.respond("stale", &id, None));
            assert!(!prompts.respond("active", "old", None));
            assert!(prompts.respond(
                "active",
                &id,
                Some(Reply {
                    answer: Zeroizing::new("789".into()),
                    confirmation: None,
                })
            ));
            assert_eq!(first.join().unwrap().unwrap().answer.as_str(), "789");
            assert!(!prompts.respond("active", &id, None));
            let second = scope.spawn(ask);
            let fresh = wait();
            assert_ne!(id, fresh);
            assert!(prompts.respond("active", &fresh, None));
            assert!(matches!(second.join().unwrap(), Err(Error::Cancelled)));
            let third = scope.spawn(ask);
            let last = wait();
            locked.store(true, Ordering::SeqCst);
            assert!(matches!(third.join().unwrap(), Err(Error::Cancelled)));
            assert!(!prompts.respond("active", &last, None));
        });
        assert!(matches!(
            operation.ask(Prompt::Pin, Instant::now(), &|| false),
            Err(Error::Transport)
        ));
        assert!(prompts.current("active").is_none());
    }

    #[test]
    fn trezor_cancel_releases_an_unseen_prompt_and_only_its_operation() {
        let prompts = Prompts::default();
        let op = prompts.start("first".into()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        thread::scope(|scope| {
            let worker = scope.spawn(move || op.ask(Prompt::Pin, deadline, &|| op.cancelled()));
            while prompts.current("first").is_none() {
                assert!(Instant::now() < deadline);
                thread::yield_now();
            }
            assert!(matches!(prompts.start("second".into()), Err(Error::Busy)));
            assert!(!prompts.cancel("stale"));
            assert!(prompts.cancel("first"));
            assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
        });
        let next = prompts.start("second".into()).unwrap();
        assert!(!prompts.cancel("first"));
        assert!(!next.cancelled());
        assert!(prompts.cancel("second"));
        assert!(next.cancelled());
        assert!(matches!(
            next.ask(Prompt::Pin, deadline, &|| false),
            Err(Error::Cancelled)
        ));
        assert!(prompts.current("second").is_none());
    }
}
