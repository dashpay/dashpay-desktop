use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use nusb::transfer::{In, Interrupt, Out};
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use nusb::{Endpoint, MaybeFuture};
use prost::Message;
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
use zeroize::Zeroize;
use zeroize::Zeroizing;

use crate::{Error, Interaction, Prompt, Reply, Result, proto, unlock::Unlock};

pub(crate) trait Link {
    fn cancelled(&self) -> bool;
    fn send(&mut self, packet: &[u8; 64], timeout: Duration) -> Result<()>;
    fn receive(&mut self, timeout: Duration) -> Result<[u8; 64]>;
    fn begin_cleanup(&mut self);
    fn prompt(&mut self, _: Prompt, _: Instant) -> Result<Reply> {
        Err(Error::Protocol)
    }
}

// nusb enumerates USB devices only on the desktop OSes: a phone never opens one.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(crate) struct Usb<'scope>(
    std::convert::Infallible,
    std::marker::PhantomData<&'scope ()>,
);

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
impl<'scope> Usb<'scope> {
    pub fn open(interaction: Interaction<'scope>) -> Result<Self> {
        if (interaction.cancelled)() {
            return Err(Error::Cancelled);
        }
        Err(Error::Missing)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
impl Link for Usb<'_> {
    fn cancelled(&self) -> bool {
        match self.0 {}
    }

    fn send(&mut self, _packet: &[u8; 64], _timeout: Duration) -> Result<()> {
        match self.0 {}
    }

    fn receive(&mut self, _timeout: Duration) -> Result<[u8; 64]> {
        match self.0 {}
    }

    fn begin_cleanup(&mut self) {
        match self.0 {}
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(crate) struct Usb<'scope> {
    reader: Endpoint<Interrupt, In>,
    writer: Endpoint<Interrupt, Out>,
    interaction: Interaction<'scope>,
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl<'scope> Usb<'scope> {
    pub fn open(interaction: Interaction<'scope>) -> Result<Self> {
        if (interaction.cancelled)() {
            return Err(Error::Cancelled);
        }
        let mut devices = nusb::list_devices()
            .wait()
            .map_err(|_| Error::Usb)?
            .filter(|info| (info.vendor_id(), info.product_id()) == (0x1209, 0x53c1));
        let device = devices.next().ok_or(Error::Missing)?;
        if devices.next().is_some() {
            return Err(Error::Multiple);
        }
        let handle = device.open().wait().map_err(|_| Error::Usb)?;
        let interface = handle.claim_interface(0).wait().map_err(|_| Error::Usb)?;
        Ok(Self {
            reader: interface.endpoint(0x81).map_err(|_| Error::Usb)?,
            writer: interface.endpoint(0x01).map_err(|_| Error::Usb)?,
            interaction,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
impl Link for Usb<'_> {
    fn cancelled(&self) -> bool {
        (self.interaction.cancelled)()
    }

    fn begin_cleanup(&mut self) {
        self.interaction.cancelled = &|| false;
    }

    fn prompt(&mut self, prompt: Prompt, deadline: Instant) -> Result<Reply> {
        (self.interaction.prompt)(prompt, deadline)
    }

    fn send(&mut self, packet: &[u8; 64], timeout: Duration) -> Result<()> {
        let mut transfer = self
            .writer
            .transfer_blocking(packet.to_vec().into(), timeout);
        transfer.buffer[..].zeroize();
        if transfer.status.is_err() || transfer.actual_len != 64 {
            return Err(Error::Transport);
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration) -> Result<[u8; 64]> {
        if self.reader.pending() == 0 {
            self.reader.submit(self.reader.allocate(64));
        }
        let start = Instant::now();
        loop {
            let remaining = timeout
                .checked_sub(start.elapsed())
                .ok_or(Error::Transport)?;
            let reply = self
                .reader
                .wait_next_complete(remaining.min(Duration::from_millis(200)));
            if self.cancelled() {
                return Err(Error::Cancelled);
            }
            if let Some(reply) = reply {
                let packet = reply.into_result().map_err(|_| Error::Transport)?;
                return packet[..].try_into().map_err(|_| Error::Protocol);
            }
        }
    }
}

const RESPONSE_WAIT: Duration = Duration::from_secs(180);
const LIMIT: usize = 64 * 1024;

pub(crate) struct Wire<LinkType> {
    link: LinkType,
    deadline: Instant,
    cancel_followup: Option<u32>,
    pub buttons: usize,
}

impl<LinkType: Link> Wire<LinkType> {
    pub fn new(link: LinkType) -> Self {
        Self {
            link,
            deadline: Instant::now() + Duration::from_secs(15 * 60),
            cancel_followup: None,
            buttons: 0,
        }
    }

    fn remaining(&self) -> Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .ok_or(Error::Transport)
    }

    fn write(&mut self, kind: u16, message: impl Message) -> Result<()> {
        let len = message.encoded_len();
        if len > LIMIT {
            return Err(Error::Unsupported);
        }
        let mut frame = Zeroizing::new(Vec::with_capacity(len + 8));
        frame.extend_from_slice(b"##");
        frame.extend_from_slice(&kind.to_be_bytes());
        frame.extend_from_slice(&(len as u32).to_be_bytes());
        message.encode(&mut *frame).map_err(|_| Error::Protocol)?;
        if self.link.cancelled() {
            return Err(Error::Cancelled);
        }
        for chunk in frame.chunks(63) {
            let mut packet = Zeroizing::new([0; 64]);
            packet[0] = b'?';
            packet[1..=chunk.len()].copy_from_slice(chunk);
            self.link
                .send(&packet, self.remaining()?.min(Duration::from_secs(2)))?;
        }
        Ok(())
    }

    fn read(&mut self, after_pin: bool) -> Result<(u16, Vec<u8>)> {
        let first = if after_pin {
            // Model One waits 2^n - 1 seconds after n failures before checking this PIN.
            let wait = self.deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                return Err(Error::PinTimeout);
            }
            match self.link.receive(wait) {
                Err(Error::Transport) if Instant::now() >= self.deadline => {
                    return Err(Error::PinTimeout);
                }
                result => result?,
            }
        } else {
            self.link.receive(self.remaining()?.min(RESPONSE_WAIT))?
        };
        if &first[..3] != b"?##" {
            return Err(Error::Protocol);
        }
        let kind = u16::from_be_bytes([first[3], first[4]]);
        let len = u32::from_be_bytes([first[5], first[6], first[7], first[8]]) as usize;
        if len > LIMIT {
            return Err(Error::Protocol);
        }
        let mut data = first[9..].to_vec();
        while data.len() < len {
            let next = self
                .link
                .receive(self.remaining()?.min(Duration::from_secs(2)))?;
            if next[0] != b'?' {
                return Err(Error::Protocol);
            }
            data.extend_from_slice(&next[1..]);
        }
        data.truncate(len);
        Ok((kind, data))
    }

    fn reply(&mut self, after_pin: bool) -> Result<(u16, Vec<u8>)> {
        Self::decode_reply(self.read(after_pin)?)
    }

    fn decode_reply((kind, bytes): (u16, Vec<u8>)) -> Result<(u16, Vec<u8>)> {
        if kind == 3 {
            let failure = proto::Failure::decode(&bytes[..]).map_err(|_| Error::Protocol)?;
            return Err(match failure.code {
                Some(4 | 6) => Error::Cancelled,
                Some(7) => Error::WrongPin,
                _ if failure.message().contains("Forbidden key path") => Error::ForbiddenPath,
                _ => Error::Refused,
            });
        }
        Ok((kind, bytes))
    }

    pub fn call<Response: Message + Default>(
        &mut self,
        kind: u16,
        message: impl Message,
        expect: u16,
    ) -> Result<Response> {
        self.exchange(kind, message, expect, None)
    }

    pub fn public_key(
        &mut self,
        request: proto::GetPublicKey,
        unlock: Option<&mut Unlock>,
    ) -> Result<proto::PublicKey> {
        self.exchange(11, request, 12, unlock)
    }

    fn exchange<Response: Message + Default>(
        &mut self,
        kind: u16,
        message: impl Message,
        expect: u16,
        mut unlock: Option<&mut Unlock>,
    ) -> Result<Response> {
        self.write(kind, message)?;
        let mut after_pin = false;
        for _ in 0..128 {
            let (reply, bytes) = self.reply(after_pin)?;
            after_pin = false;
            match reply {
                26 => {
                    self.buttons += 1;
                    self.write(27, proto::Empty {})?;
                }
                18 => {
                    let auth = unlock.as_deref_mut().ok_or(Error::Protocol)?;
                    let request =
                        proto::PinMatrixRequest::decode(&bytes[..]).map_err(|_| Error::Protocol)?;
                    if !auth.pin || request.kind != Some(1) {
                        return Err(Error::Protocol);
                    }
                    auth.pin = false;
                    self.host_reply(19, Prompt::Pin)?;
                    after_pin = true;
                }
                41 => {
                    let auth = unlock.as_deref_mut().ok_or(Error::Protocol)?;
                    if auth.pin || auth.asked {
                        return Err(Error::Protocol);
                    }
                    auth.asked = true;
                    if auth.on_device {
                        self.write(42, proto::PassphraseAck { on_device: true })?;
                    } else {
                        self.host_reply(42, auth.passphrase.take().ok_or(Error::Protocol)?)?;
                    }
                }
                _ if reply == expect => {
                    return Response::decode(&bytes[..]).map_err(|_| Error::Protocol);
                }
                _ => return Err(Error::Protocol),
            }
        }
        Err(Error::Protocol)
    }

    pub fn preview_address(&mut self, address: String) -> Result<()> {
        let deadline = self.deadline.min(Instant::now() + RESPONSE_WAIT);
        let reply = self.link.prompt(Prompt::PairAddress(address), deadline)?;
        if !reply.answer.is_empty() || reply.confirmation.is_some() {
            return Err(Error::InvalidInput);
        }
        Ok(())
    }

    fn host_reply(&mut self, kind: u16, prompt: Prompt) -> Result<()> {
        let deadline = self.deadline.min(Instant::now() + Duration::from_secs(180));
        let ack = prompt.clone().ack(self.link.prompt(prompt, deadline)?)?;
        if Instant::now() >= deadline {
            return Err(Error::Transport);
        }
        self.write(kind, ack)
    }

    fn begin_cleanup(&mut self) {
        self.link.begin_cleanup();
        self.deadline = Instant::now() + Duration::from_secs(1);
    }

    pub fn cancel(&mut self) {
        self.begin_cleanup();
        if self.write(20, proto::Empty {}).is_ok() {
            loop {
                match self.read(false) {
                    Ok((2, _)) => break,
                    Ok((3, bytes)) => {
                        // Model One can abort the PIN countdown or process Cancel just after it.
                        self.cancel_followup = match proto::Failure::decode(&bytes[..]) {
                            Ok(proto::Failure { code: Some(6), .. }) => Some(7), // PinCancelled, PinInvalid
                            Ok(proto::Failure { code: Some(7), .. }) => Some(4), // PinInvalid, ActionCancelled
                            _ => None,
                        };
                        break;
                    }
                    Ok(_) | Err(Error::Protocol) => continue,
                    Err(_) => break,
                }
            }
        }
    }

    pub fn end_session(&mut self) -> Result<()> {
        self.begin_cleanup();
        self.write(83, proto::Empty {})?;
        let mut reply = self.read(false)?;
        if let Some(code) = self.cancel_followup.take()
            && reply.0 == 3
            && proto::Failure::decode(&reply.1[..]).is_ok_and(|failure| failure.code == Some(code))
        {
            reply = self.read(false)?;
        }
        match Self::decode_reply(reply)? {
            (2, _) => Ok(()),
            _ => Err(Error::Protocol),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Account;
    use crate::tests::{ACCOUNT, account};
    use key_wallet::bip32::ChildNumber;
    use std::collections::VecDeque;

    fn failure(code: u32) -> proto::Failure {
        proto::Failure {
            code: Some(code),
            message: None,
        }
    }

    #[derive(Default)]
    struct Loopback(
        VecDeque<[u8; 64]>,
        VecDeque<(Prompt, Result<Reply>)>,
        Vec<Duration>,
    );

    impl Link for Loopback {
        fn cancelled(&self) -> bool {
            false
        }

        fn begin_cleanup(&mut self) {}

        fn send(&mut self, packet: &[u8; 64], _: Duration) -> Result<()> {
            self.0.push_back(*packet);
            Ok(())
        }

        fn prompt(&mut self, kind: Prompt, _: Instant) -> Result<Reply> {
            let (expected, reply) = self.1.pop_front().expect("unexpected host prompt");
            assert_eq!(kind, expected);
            reply
        }

        fn receive(&mut self, timeout: Duration) -> Result<[u8; 64]> {
            self.2.push(timeout);
            self.0.pop_front().ok_or(Error::Transport)
        }
    }

    fn pairing_account() -> (Account, dashcore::Address) {
        let account = account();
        let first = (account.key())
            .derive_pub(&[ChildNumber::from(0); 2])
            .unwrap();
        let address = dashcore::Address::p2pkh(
            &dashcore::PublicKey::new(first.public_key),
            account.network(),
        );
        (account, address)
    }

    #[test]
    fn pairing_previews_the_derived_address_before_requesting_device_confirmation() {
        let (account, address) = pairing_account();
        let mut wire = Wire::new(Loopback::default());
        let preview = Prompt::PairAddress(address.to_string());
        wire.link
            .1
            .push_back((preview.clone(), Err(Error::Cancelled)));
        assert_eq!(
            crate::pair_device(&mut wire, &account),
            Err(Error::Cancelled)
        );
        assert!(wire.link.0.is_empty());
        for matches in [false, true] {
            wire.link.1.push_back((
                preview.clone(),
                Ok(Reply {
                    answer: Zeroizing::new(String::new()),
                    confirmation: None,
                }),
            ));
            wire.write(
                30,
                proto::Address {
                    address: if matches {
                        address.to_string()
                    } else {
                        "other".into()
                    },
                },
            )
            .unwrap();
            let result = crate::pair_device(&mut wire, &account);
            assert_eq!(wire.read(false).unwrap().0, 29);
            if matches {
                assert_eq!(result, Ok((account.clone(), address.clone())));
            } else {
                assert_eq!(result, Err(Error::Mismatch));
            }
        }
    }

    fn queue_session_start(wire: &mut Wire<Loopback>) -> (proto::Features, proto::PublicKey) {
        let state = proto::Features {
            vendor: Some("trezor.io".into()),
            model: Some("T".into()),
            internal_model: Some("T2T1".into()),
            major_version: 2,
            minor_version: 13,
            initialized: Some(true),
            unlocked: Some(true),
            session_id: Some(vec![1; 32]),
            capabilities: vec![2],
            safety_checks: Some(0),
            ..Default::default()
        };
        let key = proto::PublicKey {
            xpub: ACCOUNT.into(),
            ..Default::default()
        };
        wire.write(17, state.clone()).unwrap();
        wire.write(12, key.clone()).unwrap();
        wire.write(17, state.clone()).unwrap();
        (state, key)
    }

    #[test]
    fn device_rejection_after_preview_cancels_pairing_and_ends_the_session() {
        let (account, address) = pairing_account();
        let mut wire = Wire::new(Loopback::default());
        queue_session_start(&mut wire);
        wire.link.1.push_back((
            Prompt::PairAddress(address.to_string()),
            Ok(Reply {
                answer: Zeroizing::new(String::new()),
                confirmation: None,
            }),
        ));
        wire.write(26, proto::Empty {}).unwrap();
        wire.write(3, failure(4)).unwrap();
        wire.write(3, failure(4)).unwrap();
        wire.write(2, proto::Empty {}).unwrap();

        let result = crate::session(
            &mut wire.link,
            account.network(),
            account.path(),
            None,
            crate::pair_device,
        );
        assert_eq!(result, Err(Error::Cancelled));
        assert!(wire.link.1.is_empty());
        for expected in [0, 11, 0, 29, 27, 20, 83] {
            let (kind, bytes) = wire.read(false).unwrap();
            assert_eq!(kind, expected);
            if kind == 29 {
                assert!(proto::GetAddress::decode(&bytes[..]).unwrap().show_display);
            }
        }
        assert!(wire.link.0.is_empty());
    }

    #[test]
    fn established_sessions_end_on_success_refusal_and_account_mismatch() {
        let account = account();
        let wrong = Account::new(
            "m/44'/1'/0'/1".parse().unwrap(),
            account.key().derive_pub(&[ChildNumber::from(1)]).unwrap(),
        )
        .unwrap();
        for outcome in [Ok(()), Err(Error::Refused), Err(Error::Mismatch)] {
            let mut wire = Wire::new(Loopback::default());
            let (state, key) = queue_session_start(&mut wire);
            if outcome.is_ok() {
                wire.write(17, state.clone()).unwrap();
                wire.write(12, key.clone()).unwrap();
            } else {
                wire.write(3, failure(4)).unwrap();
            }
            wire.write(
                if outcome == Err(Error::Refused) { 3 } else { 2 },
                proto::Empty {},
            )
            .unwrap();
            let expected = if outcome == Err(Error::Mismatch) {
                &wrong
            } else {
                &account
            };
            let result = crate::session(
                &mut wire.link,
                account.network(),
                account.path(),
                Some(expected),
                |device, _| {
                    assert_ne!(outcome, Err(Error::Mismatch));
                    device.buttons += 1;
                    if outcome.is_ok() {
                        Ok(())
                    } else {
                        Err(Error::Refused)
                    }
                },
            );
            assert_eq!(result, outcome);
            let mut sent = Vec::new();
            while !wire.link.0.is_empty() {
                sent.push(wire.read(false).unwrap().0);
            }
            if result.is_ok() {
                assert_eq!(sent, [0, 11, 0, 0, 11, 83]);
            } else {
                assert_eq!(sent, [0, 11, 0, 20, 83]);
            }
        }
    }

    impl Link for &mut Loopback {
        fn cancelled(&self) -> bool {
            (**self).cancelled()
        }

        fn begin_cleanup(&mut self) {
            (**self).begin_cleanup();
        }

        fn send(&mut self, packet: &[u8; 64], timeout: Duration) -> Result<()> {
            (**self).send(packet, timeout)
        }

        fn prompt(&mut self, kind: Prompt, deadline: Instant) -> Result<Reply> {
            (**self).prompt(kind, deadline)
        }

        fn receive(&mut self, timeout: Duration) -> Result<[u8; 64]> {
            (**self).receive(timeout)
        }
    }

    #[test]
    fn model_one_unlocks_once_and_sends_an_explicit_standard_wallet() {
        let mut wire = Wire::new(Loopback::default());
        let mut unlock = Unlock {
            pin: true,
            passphrase: Some(Prompt::PairPassphrase),
            on_device: false,
            asked: false,
        };
        for (prompt, value) in [(Prompt::Pin, "789"), (Prompt::PairPassphrase, "")] {
            wire.link.1.push_back((
                prompt,
                Ok(Reply {
                    answer: Zeroizing::new(value.into()),
                    confirmation: None,
                }),
            ));
        }
        wire.write(18, proto::PinMatrixRequest { kind: Some(1) })
            .unwrap();
        wire.write(41, proto::Empty {}).unwrap();
        wire.write(12, proto::PublicKey::default()).unwrap();
        wire.public_key(Default::default(), Some(&mut unlock))
            .unwrap();
        assert!(wire.link.1.is_empty());
        assert!(!unlock.pin && unlock.asked);
        let [initial, pin, passphrase] = wire.link.2.as_slice() else {
            panic!("unexpected receive sequence");
        };
        assert_eq!(*initial, RESPONSE_WAIT);
        assert!(*pin > Duration::from_secs(511) && *pin <= Duration::from_secs(900));
        assert_eq!(*passphrase, RESPONSE_WAIT);
        assert_eq!(wire.read(false).unwrap().0, 11);
        assert_eq!(wire.read(false).unwrap(), (19, b"\x0a\x03789".to_vec()));
        assert_eq!(wire.read(false).unwrap(), (42, vec![10, 0]));
    }

    #[test]
    fn pin_wait_distinguishes_session_expiry_from_a_disconnect() {
        let mut wire = Wire::new(Loopback::default());
        assert_eq!(wire.reply(true), Err(Error::Transport));
        wire.deadline = Instant::now();
        assert_eq!(wire.reply(true), Err(Error::PinTimeout));
        assert_eq!(wire.reply(false), Err(Error::Transport));
    }

    #[test]
    fn mistyped_hidden_wallet_never_sends_an_ack() {
        let mut wire = Wire::new(Loopback::default());
        let mut unlock = Unlock {
            pin: false,
            passphrase: Some(Prompt::PairPassphrase),
            on_device: false,
            asked: false,
        };
        wire.link.1.push_back((
            Prompt::PairPassphrase,
            Ok(Reply {
                answer: Zeroizing::new("fixture".into()),
                confirmation: Some(Zeroizing::new("fixture ".into())),
            }),
        ));
        wire.write(41, proto::Empty {}).unwrap();
        assert_eq!(
            wire.public_key(Default::default(), Some(&mut unlock)),
            Err(Error::PassphraseMismatch)
        );
        assert_eq!(wire.read(false).unwrap().0, 11);
        assert!(wire.link.0.is_empty());
    }

    #[test]
    fn only_current_pin_during_one_unlock_can_prompt() {
        for kind in [None, Some(2), Some(3), Some(4), Some(5), Some(99)] {
            let mut wire = Wire::new(Loopback::default());
            let mut unlock = Unlock {
                pin: true,
                passphrase: None,
                on_device: false,
                asked: false,
            };
            wire.write(18, proto::PinMatrixRequest { kind }).unwrap();
            assert_eq!(
                wire.public_key(Default::default(), Some(&mut unlock)),
                Err(Error::Protocol)
            );
        }
        for kind in [18, 41] {
            let mut wire = Wire::new(Loopback::default());
            wire.write(kind, proto::PinMatrixRequest { kind: Some(1) })
                .unwrap();
            assert_eq!(
                wire.public_key(Default::default(), None),
                Err(Error::Protocol)
            );
        }
        let mut wire = Wire::new(Loopback::default());
        let mut unlock = Unlock {
            pin: true,
            passphrase: None,
            on_device: false,
            asked: false,
        };
        wire.write(18, proto::PinMatrixRequest { kind: Some(1) })
            .unwrap();
        wire.write(3, failure(7)).unwrap();
        wire.link.1.push_back((
            Prompt::Pin,
            Ok(Reply {
                answer: Zeroizing::new("123".into()),
                confirmation: None,
            }),
        ));
        assert_eq!(
            wire.public_key(Default::default(), Some(&mut unlock)),
            Err(Error::WrongPin)
        );
        assert_eq!(wire.read(false).unwrap().0, 11);
        assert_eq!(wire.read(false).unwrap().0, 19);
        assert!(wire.link.0.is_empty());
    }

    #[test]
    fn model_t_never_asks_the_host_for_secrets() {
        let mut wire = Wire::new(Loopback::default());
        let mut unlock = Unlock::new(crate::Model::Touch, &proto::Features::default(), true);
        wire.write(41, proto::Empty {}).unwrap();
        wire.write(41, proto::Empty {}).unwrap();
        assert_eq!(
            wire.public_key(Default::default(), Some(&mut unlock)),
            Err(Error::Protocol)
        );
        assert_eq!(wire.read(false).unwrap().0, 11);
        assert_eq!(wire.read(false).unwrap(), (42, vec![24, 1]));
        assert!(wire.link.0.is_empty());
        wire.write(18, proto::PinMatrixRequest { kind: Some(1) })
            .unwrap();
        assert_eq!(
            wire.public_key(Default::default(), Some(&mut unlock)),
            Err(Error::Protocol)
        );
    }

    #[test]
    fn cancelled_mid_frame_drains_continuations_before_the_next_request() {
        let mut wire = Wire::new(Loopback::default());
        wire.write(
            30,
            proto::Address {
                address: "a".repeat(256),
            },
        )
        .unwrap();
        wire.link.0.pop_front();
        wire.write(3, failure(4)).unwrap();
        wire.write(2, proto::Empty {}).unwrap();
        wire.write(17, proto::Empty {}).unwrap();
        wire.cancel();
        wire.end_session().unwrap();
        let _: proto::Empty = wire.call(0, proto::Empty {}, 17).unwrap();
        for kind in [20, 83, 0] {
            assert_eq!(wire.read(false).unwrap(), (kind, vec![]));
        }
        assert!(wire.link.0.is_empty());
    }

    #[test]
    fn lock_finishes_the_current_frame_and_only_allows_cleanup() {
        #[derive(Default)]
        struct LockAfterFirstPacket {
            locked: bool,
            sent: Vec<[u8; 64]>,
        }
        impl Link for LockAfterFirstPacket {
            fn cancelled(&self) -> bool {
                self.locked
            }

            fn begin_cleanup(&mut self) {
                self.locked = false;
            }

            fn send(&mut self, packet: &[u8; 64], _: Duration) -> Result<()> {
                self.sent.push(*packet);
                self.locked = true;
                Ok(())
            }

            fn receive(&mut self, _: Duration) -> Result<[u8; 64]> {
                let mut packet = [0; 64];
                packet[..5].copy_from_slice(b"?##\x00\x02");
                Ok(packet)
            }
        }
        for cancel in [true, false] {
            let mut wire = Wire::new(LockAfterFirstPacket::default());
            let message = proto::SignMessage {
                message: vec![1; 512],
                ..Default::default()
            };
            let count = (message.encoded_len() + 8).div_ceil(63);
            wire.write(38, message).unwrap();
            assert_eq!(wire.link.sent.len(), count);
            assert_eq!(wire.write(19, proto::Empty {}), Err(Error::Cancelled));
            if cancel {
                wire.cancel();
            }
            wire.end_session().unwrap();
            let cleanup: Vec<_> = wire.link.sent[count..]
                .iter()
                .map(|packet| packet[4])
                .collect();
            assert_eq!(cleanup, if cancel { vec![20, 83] } else { vec![83] });
        }
    }

    #[test]
    fn pin_cancellation_drains_an_optional_countdown_failure_before_session_end() {
        for failures in [&[6][..], &[6, 7], &[7, 4]] {
            let mut wire = Wire::new(Loopback::default());
            for &code in failures {
                wire.write(3, failure(code)).unwrap();
            }
            wire.write(2, proto::Empty {}).unwrap();
            wire.write(17, proto::Empty {}).unwrap();
            wire.cancel();
            wire.end_session().unwrap();
            let _: proto::Empty = wire.call(0, proto::Empty {}, 17).unwrap();
            for kind in [20, 83, 0] {
                assert_eq!(wire.read(false).unwrap(), (kind, vec![]));
            }
            assert!(wire.link.0.is_empty());
        }
    }

    #[test]
    fn a_path_strict_safety_checks_refuse_has_its_own_error() {
        // A release's text, then a debug build's.
        for text in [
            "Forbidden key path",
            "fsm_msg_coin.h:274:Forbidden key path",
        ] {
            let mut wire = Wire::new(Loopback::default());
            let refusal = proto::Failure {
                code: Some(3),
                message: Some(text.into()),
            };
            wire.write(3, refusal).unwrap();
            assert_eq!(wire.reply(false), Err(Error::ForbiddenPath));
        }
    }

    #[test]
    fn end_session_preserves_device_failure_codes() {
        for (code, expected) in [
            (4, Error::Cancelled),
            (6, Error::Cancelled),
            (7, Error::WrongPin),
            (1, Error::Refused),
        ] {
            let mut wire = Wire::new(Loopback::default());
            wire.write(3, failure(code)).unwrap();
            assert_eq!(wire.end_session(), Err(expected));
        }
    }

    #[test]
    fn cancellation_drains_the_reply_even_with_an_in_flight_prompt() {
        let mut wire = Wire::new(Loopback::default());
        wire.write(26, proto::Empty {}).unwrap();
        wire.write(3, failure(4)).unwrap();
        wire.cancel();
        assert_eq!(wire.read(false).unwrap(), (20, vec![]));
        assert!(wire.link.0.is_empty());
    }

    #[test]
    fn framing_checks_header_length_and_every_continuation() {
        let mut wire = Wire::new(Loopback::default());
        let message = proto::Address {
            address: "a".repeat(256),
        };
        wire.write(30, message.clone()).unwrap();
        assert_eq!(wire.read(false).unwrap(), (30, message.encode_to_vec()));
        wire.write(30, message.clone()).unwrap();
        wire.link.0[1][0] = 0;
        assert_eq!(wire.read(false), Err(Error::Protocol));
        assert_eq!(wire.read(false), Err(Error::Protocol));
        let mut wire = Wire::new(Loopback::default());
        wire.write(30, message.clone()).unwrap();
        wire.link.0[0][5..9].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(wire.read(false), Err(Error::Protocol));
        let mut wire = Wire::new(Loopback::default());
        wire.write(30, message.clone()).unwrap();
        wire.link.0.pop_back();
        assert_eq!(wire.read(false), Err(Error::Transport));
        wire.deadline = Instant::now();
        assert_eq!(wire.write(30, message), Err(Error::Transport));
    }
}
