//! The answers to "Wait for Wi-Fi?", one small file per network beside its
//! data, so that they hold after a restart too.

use std::io;
use std::path::PathBuf;

use super::rules::{Answer, Choice};

pub(super) struct Answers {
    root: PathBuf,
}

fn file(network: &str) -> String {
    format!("wifi-answer-{network}.json")
}

impl Answers {
    pub(super) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// One that cannot be read holds the download back: the user is told that
    /// it waits, and can start it.
    pub(super) fn read(&self, network: &str) -> Option<Answer> {
        let read = std::fs::read(self.root.join(file(network)))
            .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?));
        match read {
            Ok(answer) => Some(answer),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!(error = %e, "the answer about Wi-Fi was not read");
                Some(Answer::settled(Choice::Wait, None))
            }
        }
    }

    pub(super) fn write(&self, network: &str, answer: Option<&Answer>) -> io::Result<()> {
        let Some(answer) = answer else {
            return match std::fs::remove_file(self.root.join(file(network))) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        };
        let bytes = serde_json::to_vec(answer)?;
        crate::device_unlock::replace_file(&self.root, &file(network), &bytes, |_| Ok(()))
    }
}
