use std::time::Instant;

use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::{Error, Result, proto};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    PairAddress(String),
    Pin,
    PairPassphrase,
    Passphrase,
}

pub struct Reply {
    pub answer: Zeroizing<String>,
    pub confirmation: Option<Zeroizing<String>>,
}

pub struct Interaction<'scope> {
    pub cancelled: &'scope dyn Fn() -> bool,
    pub prompt: &'scope dyn Fn(Prompt, Instant) -> Result<Reply>,
}

fn normalize(text: &str) -> Result<Zeroizing<String>> {
    let mut result = Zeroizing::new(String::with_capacity(50));
    for character in text.nfkd() {
        if character == '\0' || result.len() + character.len_utf8() > 50 {
            return Err(Error::InvalidInput);
        }
        result.push(character);
    }
    Ok(result)
}

impl Prompt {
    pub(crate) fn ack(self, reply: Reply) -> Result<proto::HostAck> {
        let mut value = match self {
            Self::PairAddress(_) => return Err(Error::Protocol),
            Self::Pin => {
                if !(1..=50).contains(&reply.answer.len())
                    || !reply
                        .answer
                        .bytes()
                        .all(|position| (b'1'..=b'9').contains(&position))
                    || reply.confirmation.is_some()
                {
                    return Err(Error::InvalidInput);
                }
                reply.answer
            }
            Self::Passphrase | Self::PairPassphrase => {
                let value = normalize(&reply.answer)?;
                if self == Self::PairPassphrase && !value.is_empty() {
                    let check = reply.confirmation.ok_or(Error::PassphraseMismatch)?;
                    if value != normalize(&check)? {
                        return Err(Error::PassphraseMismatch);
                    }
                } else if reply.confirmation.is_some() {
                    return Err(Error::InvalidInput);
                }
                value
            }
        };
        Ok(proto::HostAck {
            value: std::mem::take(&mut *value),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Model {
    One,
    Touch,
}

impl Model {
    pub fn check(state: &proto::Features, resumed: bool, strict: bool) -> Result<Self> {
        let version = (
            state.major_version,
            state.minor_version,
            state.patch_version,
        );
        let model = match (state.model(), state.internal_model.as_deref()) {
            ("1", None | Some("T1B1")) => {
                if !((1, 12, 1)..(1, 16, 0)).contains(&version) {
                    return Err(Error::Version);
                }
                if state.fw_vendor() != "SatoshiLabs"
                    && !(cfg!(test) && state.fw_vendor() == "EMULATOR")
                {
                    return Err(Error::Firmware);
                }
                Self::One
            }
            ("T", Some("T2T1")) => {
                if version.0 != 2 || !(9..=13).contains(&version.1) {
                    return Err(Error::Version);
                }
                Self::Touch
            }
            _ => return Err(Error::Model),
        };
        if state.vendor() != "trezor.io" || state.firmware_corrupted() {
            return Err(Error::Firmware);
        }
        if state.bootloader_mode() || state.recovery_status() != 0 || !state.initialized() {
            return Err(Error::NotReady);
        }
        if !state.capabilities.contains(&2) {
            return Err(Error::Universal);
        }
        if resumed && !state.unlocked() {
            return Err(Error::Cancelled);
        }
        // Strict (0), or prompt until unplugged or for good (2, 1): the
        // device warns of a path that is not a Dash account's.
        let safe = match state.safety_checks {
            Some(0) => true,
            Some(1 | 2) => !strict,
            _ => false,
        };
        if (model == Self::One || state.unlocked()) && !safe {
            return Err(Error::Safety);
        }
        if state.no_backup()
            || state.unfinished_backup()
            || state.backup_availability() == 1
            || (model == Self::One
                && state.unlocked()
                && (state.no_backup.is_none()
                    || state.unfinished_backup.is_none()
                    || !matches!(state.backup_availability, Some(0 | 2))))
        {
            return Err(Error::Backup);
        }
        Ok(model)
    }
}

pub(crate) struct Unlock {
    pub pin: bool,
    pub passphrase: Option<Prompt>,
    pub asked: bool,
    pub on_device: bool,
}

impl Unlock {
    pub fn new(model: Model, state: &proto::Features, pairing: bool) -> Self {
        let pin = model == Model::One && state.pin_protection() && !state.unlocked();
        Self {
            pin,
            passphrase: (model == Model::One && (state.passphrase_protection() || pin)).then_some(
                if pairing {
                    Prompt::PairPassphrase
                } else {
                    Prompt::Passphrase
                },
            ),
            asked: false,
            on_device: model == Model::Touch,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> proto::Features {
        proto::Features {
            vendor: Some("trezor.io".into()),
            fw_vendor: Some("SatoshiLabs".into()),
            model: Some("1".into()),
            major_version: 1,
            minor_version: 12,
            patch_version: 1,
            capabilities: vec![2],
            initialized: Some(true),
            unlocked: Some(true),
            safety_checks: Some(0),
            backup_availability: Some(0),
            no_backup: Some(false),
            unfinished_backup: Some(false),
            ..Default::default()
        }
    }

    #[test]
    fn legacy_features_without_an_internal_name_still_require_signed_universal_firmware() {
        let check = |state| Model::check(&state, false, true);
        assert_eq!(check(one()), Ok(Model::One));
        let mut state = one();
        state.patch_version = 0;
        assert_eq!(check(state.clone()), Err(Error::Version));
        state.minor_version = 15;
        assert_eq!(check(state.clone()), Ok(Model::One));
        state.minor_version = 16;
        assert_eq!(check(state), Err(Error::Version));
        for model in ["T2B1", "T3B1", "T3T1", "T3W1", "T2T1"] {
            assert_eq!(
                check(proto::Features {
                    internal_model: Some(model.into()),
                    ..one()
                }),
                Err(Error::Model)
            );
        }
        assert_eq!(
            check(proto::Features {
                fw_vendor: None,
                ..one()
            }),
            Err(Error::Firmware)
        );
        assert_eq!(
            check(proto::Features {
                capabilities: vec![1, 5],
                ..one()
            }),
            Err(Error::Universal)
        );
        assert_eq!(
            check(proto::Features {
                initialized: Some(false),
                ..one()
            }),
            Err(Error::NotReady)
        );
        assert_eq!(
            check(proto::Features {
                safety_checks: Some(1),
                ..one()
            }),
            Err(Error::Safety)
        );
        for (level, allowed) in [
            (Some(0), true),
            (Some(1), true),
            (Some(2), true),
            (Some(3), false),
            (None, false),
        ] {
            let state = proto::Features {
                safety_checks: level,
                ..one()
            };
            assert_eq!(
                Model::check(&state, true, false).is_ok(),
                allowed,
                "{level:?}"
            );
            assert_eq!(
                Model::check(&state, true, true).is_ok(),
                level == Some(0),
                "{level:?}"
            );
        }
        for state in [
            proto::Features {
                backup_availability: Some(1),
                ..one()
            },
            proto::Features {
                no_backup: Some(true),
                ..one()
            },
            proto::Features {
                unfinished_backup: Some(true),
                ..one()
            },
            proto::Features {
                backup_availability: None,
                ..one()
            },
        ] {
            assert_eq!(Model::check(&state, true, true), Err(Error::Backup));
        }
    }

    fn reply(answer: &str, confirmation: Option<&str>) -> Reply {
        Reply {
            answer: Zeroizing::new(answer.into()),
            confirmation: confirmation.map(|value| Zeroizing::new(value.into())),
        }
    }

    #[test]
    fn model_t_version_and_unlock_boundaries() {
        for minor_version in [8, 9, 13, 14] {
            let mut state = proto::Features {
                model: Some("T".into()),
                internal_model: Some("T2T1".into()),
                major_version: 2,
                minor_version,
                fw_vendor: None,
                ..one()
            };
            if matches!(minor_version, 8 | 14) {
                assert_eq!(Model::check(&state, false, true), Err(Error::Version));
                continue;
            }
            assert_eq!(Model::check(&state, true, true), Ok(Model::Touch));
            state.unlocked = Some(false);
            state.safety_checks = None;
            assert_eq!(Model::check(&state, false, true), Ok(Model::Touch));
            assert_eq!(Model::check(&state, true, true), Err(Error::Cancelled));
        }
    }

    #[test]
    fn a_locked_one_needs_pin_protection_to_defer_the_passphrase_check() {
        let mut state = one();
        state.unlocked = Some(false);
        let unlock = Unlock::new(Model::One, &state, true);
        assert!(!unlock.pin && unlock.passphrase.is_none());
        state.pin_protection = Some(true);
        let unlock = Unlock::new(Model::One, &state, true);
        assert!(unlock.pin);
        assert_eq!(unlock.passphrase, Some(Prompt::PairPassphrase));
    }

    #[test]
    fn validate_positions_and_confirm_normalized_hidden_wallet_before_ack() {
        for invalid in ["", "0", "1a", &"1".repeat(51)] {
            assert!(matches!(
                Prompt::Pin.ack(reply(invalid, None)),
                Err(Error::InvalidInput)
            ));
        }
        assert!(Prompt::Pin.ack(reply(&"9".repeat(50), None)).is_ok());
        for check in [None, Some("other"), Some("word ")] {
            assert!(matches!(
                Prompt::PairPassphrase.ack(reply("word", check)),
                Err(Error::PassphraseMismatch)
            ));
        }
        let ack = Prompt::PairPassphrase
            .ack(reply(" é ", Some(" e\u{301} ")))
            .unwrap();
        assert_eq!(ack.value, " e\u{301} ");
        assert!(Prompt::Passphrase.ack(reply(&"a".repeat(50), None)).is_ok());
        for invalid in ["a\0b", &"é".repeat(17)] {
            assert!(matches!(
                Prompt::Passphrase.ack(reply(invalid, None)),
                Err(Error::InvalidInput)
            ));
        }
    }
}
