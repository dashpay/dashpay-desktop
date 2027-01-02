//! The app PIN (docs/design/MOBILE-UNLOCK.md, "App PIN"): the seal and the
//! attempt gate on their own, then the commands against a real engine and
//! vault with the phone's secure store and boot clock replaced by fakes.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dw_vault::fault::Fault;
use serde_json::{Value, json};
use tauri::Manager;
use zeroize::Zeroizing;

use crate::device_unlock::fake::{FakeStore, HELD, Outcome};
use crate::device_unlock::{
    DeviceKeyState, DeviceSecret, DeviceStoreError, DeviceUnavailableReason, PinMark, PinProbe,
};
use crate::device_unlock_tests::{UNCLEAR_NEW, UNCLEAR_OLD, UNDONE, fail_vault_writes, promptly};
use crate::ipc_tests::Demo;
use crate::pin_unlock::{
    self, AttemptRecord, BootClock, BootInstant, Cap, MARK_LEN, OpenError, PIN_MAX_ATTEMPTS,
    PinItems, PinRefusal, RECORD_LEN, SEALED_LEN,
};
use crate::state::AppState;

const PIN: &str = "482916";
const OTHER: &str = "000000";
const SHORT: &str = "4829";
const SHORT_OTHER: &str = "0000";
const LABEL: &str = "dw-pin-00112233445566778899aabbccddeeff";

/// A boot clock the test moves.
pub(crate) struct FakeClock(Mutex<BootInstant>);

impl FakeClock {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(BootInstant::boot(1_000_000))))
    }

    pub fn advance_secs(&self, secs: u64) {
        self.0.lock().unwrap().since_boot_ms += secs * 1000;
    }

    /// A reboot `after_secs` ago: the boot clock restarts from zero.
    pub fn reboot(&self, after_secs: u64) {
        *self.0.lock().unwrap() = BootInstant::boot(after_secs * 1000);
    }

    /// Readings from now on are `at`'s clock (a process's stand-in, or the boot clock again).
    pub fn switch(&self, at: BootInstant) {
        *self.0.lock().unwrap() = at;
    }
}

impl BootClock for FakeClock {
    fn now(&self) -> Result<BootInstant, DeviceStoreError> {
        Ok(*self.0.lock().unwrap())
    }
}

fn secret() -> DeviceSecret {
    DeviceSecret::from_key(Zeroizing::new(vec![7u8; 32])).unwrap()
}

/// One slot's items in memory; `crash_on_seal` stands for the process
/// ending after the record was written and before the PIN was tried.
#[derive(Default)]
struct MemItems {
    record: RefCell<Option<Vec<u8>>>,
    seal: RefCell<Option<Vec<u8>>>,
    crash_on_seal: RefCell<bool>,
    destroyed: RefCell<bool>,
    /// The store answers `KeyLost` for the seal while it holds it (a store
    /// failure mapped as a lost key).
    seal_reads_lost: RefCell<bool>,
    /// What the store says of the seal's key, when it says other than
    /// present/missing by the entry.
    seal_key: RefCell<Option<DeviceKeyState>>,
    /// The next this many resets of the record (writes of no failures) fail.
    reset_failures: RefCell<usize>,
    /// The next this many reads of the record fail.
    read_failures: RefCell<usize>,
}

impl MemItems {
    fn sealed(pin: &str) -> Self {
        let items = Self::default();
        *items.seal.borrow_mut() = Some(pin_unlock::seal(pin, &secret(), LABEL).unwrap().to_vec());
        *items.record.borrow_mut() = Some(AttemptRecord::default().encode().to_vec());
        items
    }

    fn record(&self) -> AttemptRecord {
        AttemptRecord::decode(self.record.borrow().as_ref().unwrap()).unwrap()
    }
}

impl PinItems for MemItems {
    fn read_record(&self) -> Result<Option<Zeroizing<Vec<u8>>>, DeviceStoreError> {
        let mut failing = self.read_failures.borrow_mut();
        if *failing > 0 {
            *failing -= 1;
            return Err(DeviceStoreError::Failed(
                "the store refused the read".into(),
            ));
        }
        Ok(self.record.borrow().clone().map(Zeroizing::new))
    }
    fn write_record(&self, record: &[u8]) -> Result<(), DeviceStoreError> {
        if AttemptRecord::decode(record).is_some_and(|r| r.failures == 0) {
            let mut failing = self.reset_failures.borrow_mut();
            if *failing > 0 {
                *failing -= 1;
                return Err(DeviceStoreError::Failed(
                    "the store refused the write".into(),
                ));
            }
        }
        *self.record.borrow_mut() = Some(record.to_vec());
        // The write is durable; the process ends before the PIN is tried.
        if AttemptRecord::decode(record).is_some_and(|r| r.failures > 0)
            && self.crash_on_seal.replace(false)
        {
            return Err(DeviceStoreError::Failed("the process ended".into()));
        }
        Ok(())
    }
    fn read_seal(&self) -> Result<Zeroizing<Vec<u8>>, DeviceStoreError> {
        if *self.seal_reads_lost.borrow() || self.seal_key.borrow().is_some() {
            return Err(DeviceStoreError::KeyLost("the store said so".into()));
        }
        self.seal
            .borrow()
            .clone()
            .map(Zeroizing::new)
            .ok_or_else(|| DeviceStoreError::KeyLost("no entry".into()))
    }
    fn seal_state(&self) -> Result<DeviceKeyState, DeviceStoreError> {
        Ok(self
            .seal_key
            .borrow()
            .unwrap_or(if self.seal.borrow().is_some() {
                DeviceKeyState::Present
            } else {
                DeviceKeyState::Missing
            }))
    }
    fn record_state(&self) -> Result<DeviceKeyState, DeviceStoreError> {
        Ok(if self.record.borrow().is_some() {
            DeviceKeyState::Present
        } else {
            DeviceKeyState::Missing
        })
    }
    fn destroy(&self) -> Result<(), DeviceStoreError> {
        *self.seal.borrow_mut() = None;
        *self.record.borrow_mut() = None;
        *self.destroyed.borrow_mut() = true;
        Ok(())
    }
}

/// The right PIN on the last attempt, whose reset of the record fails: retried at once, and
/// when every try fails, owed to the next read of the record in this process (a status read or
/// the next attempt), which resets it while nothing was counted since. Its own label: the owed
/// resets are the process's.
#[test]
fn a_right_last_pin_whose_reset_fails_never_leaves_the_pin_out_of_attempts() {
    const B4: &str = "dw-pin-b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4";
    let run = |label: &str, failing: usize| {
        let items = MemItems::default();
        *items.seal.borrow_mut() = Some(pin_unlock::seal(PIN, &secret(), label).unwrap().to_vec());
        *items.record.borrow_mut() = Some(AttemptRecord::default().encode().to_vec());
        let clock = FakeClock::new();
        for _ in 1..PIN_MAX_ATTEMPTS {
            clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 1));
            assert!(matches!(
                pin_unlock::attempt(&items, &*clock, OTHER, label, Cap::Destroys),
                Err(PinRefusal::Wrong { .. })
            ));
        }
        clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 1));
        *items.reset_failures.borrow_mut() = failing;
        assert!(pin_unlock::attempt(&items, &*clock, PIN, label, Cap::Destroys).is_ok());
        (items, clock)
    };
    // One failed try: the retry resets it.
    let (items, clock) = run(B4, 1);
    assert_eq!(items.record().failures, 0);
    assert!(pin_unlock::attempt(&items, &*clock, PIN, B4, Cap::Destroys).is_ok());
    // Every try fails: this unlock stands; the next status read resets the record.
    let (items, clock) = run(B4, pin_unlock::RESET_TRIES);
    assert_eq!(items.record().failures, PIN_MAX_ATTEMPTS);
    let (record, _) = pin_unlock::record_now(&items, &*clock, B4, Cap::Destroys).unwrap();
    assert_eq!(record.failures, 0);
    assert!(pin_unlock::attempt(&items, &*clock, PIN, B4, Cap::Destroys).is_ok());
    assert!(!*items.destroyed.borrow());
    // The next attempt itself settles it, and a right PIN still opens.
    let (items, clock) = run(B4, pin_unlock::RESET_TRIES);
    assert!(pin_unlock::attempt(&items, &*clock, PIN, B4, Cap::Destroys).is_ok());
    assert_eq!(items.record().failures, 0);
    // A store that refuses the owed reset too: the record stays at the cap and the next attempt
    // destroys (the disclosed residual).
    let (items, clock) = run(B4, pin_unlock::RESET_TRIES * 2);
    assert!(matches!(
        pin_unlock::attempt(&items, &*clock, OTHER, B4, Cap::Destroys),
        Err(PinRefusal::Destroyed)
    ));
    assert!(*items.destroyed.borrow());
}

/// An owed reset whose record can't be read stays owed for the next read.
#[test]
fn an_owed_reset_outlives_a_record_it_could_not_read() {
    const LABEL_READ: &str = "dw-pin-b4d0d0d0d0d0d0d0d0d0d0d0d0d0d0d0";
    let items = MemItems::default();
    *items.seal.borrow_mut() = Some(
        pin_unlock::seal(PIN, &secret(), LABEL_READ)
            .unwrap()
            .to_vec(),
    );
    *items.record.borrow_mut() = Some(AttemptRecord::default().encode().to_vec());
    let clock = FakeClock::new();
    *items.reset_failures.borrow_mut() = pin_unlock::RESET_TRIES;
    assert!(pin_unlock::attempt(&items, &*clock, PIN, LABEL_READ, Cap::Destroys).is_ok());
    assert_eq!(items.record().failures, 1);
    *items.read_failures.borrow_mut() = 1;
    let (record, _) = pin_unlock::record_now(&items, &*clock, LABEL_READ, Cap::Destroys).unwrap();
    assert_eq!(record.failures, 1);
    let (record, _) = pin_unlock::record_now(&items, &*clock, LABEL_READ, Cap::Destroys).unwrap();
    assert_eq!(record.failures, 0);
}

/// An owed reset never resets an attempt counted after the right one.
#[test]
fn an_owed_reset_never_resets_an_attempt_counted_since() {
    const B4: &str = "dw-pin-b4c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0";
    let items = MemItems::default();
    *items.seal.borrow_mut() = Some(pin_unlock::seal(PIN, &secret(), B4).unwrap().to_vec());
    *items.record.borrow_mut() = Some(AttemptRecord::default().encode().to_vec());
    let clock = FakeClock::new();
    *items.reset_failures.borrow_mut() = pin_unlock::RESET_TRIES * 2;
    assert!(pin_unlock::attempt(&items, &*clock, PIN, B4, Cap::Destroys).is_ok());
    assert_eq!(items.record().failures, 1);
    // The owed reset fails again, and the wrong attempt counts on top.
    assert!(matches!(
        pin_unlock::attempt(&items, &*clock, OTHER, B4, Cap::Destroys),
        Err(PinRefusal::Wrong { .. })
    ));
    assert_eq!(items.record().failures, 2);
    let (record, _) = pin_unlock::record_now(&items, &*clock, B4, Cap::Destroys).unwrap();
    assert_eq!(record.failures, 2);
}

fn attempt(items: &MemItems, clock: &FakeClock, pin: &str) -> Result<DeviceSecret, PinRefusal> {
    pin_unlock::attempt(items, clock, pin, LABEL, Cap::Destroys)
}

fn attempt_waiting(
    items: &MemItems,
    clock: &FakeClock,
    pin: &str,
) -> Result<DeviceSecret, PinRefusal> {
    pin_unlock::attempt(items, clock, pin, LABEL, Cap::Waits)
}

// ---------------------------------------------------------------- the seal

#[test]
fn the_seal_opens_only_with_its_pin_and_label() {
    let sealed = pin_unlock::seal(PIN, &secret(), LABEL).unwrap();
    assert_eq!(sealed.len(), SEALED_LEN);
    assert_eq!(
        pin_unlock::open(PIN, &sealed, LABEL).unwrap().bytes(),
        secret().bytes()
    );
    assert_eq!(
        pin_unlock::open(OTHER, &sealed, LABEL).err(),
        Some(OpenError::Wrong)
    );
    // Another slot's label (a blob moved between slots) is a wrong PIN, not a key.
    let other_label = "dw-pin-ffeeddccbbaa99887766554433221100";
    assert_eq!(
        pin_unlock::open(PIN, &sealed, other_label).err(),
        Some(OpenError::Wrong)
    );
}

#[test]
fn a_truncated_or_altered_seal_opens_nothing() {
    let sealed = pin_unlock::seal(PIN, &secret(), LABEL).unwrap();
    assert_eq!(
        pin_unlock::open(PIN, &sealed[..SEALED_LEN - 1], LABEL).err(),
        Some(OpenError::Malformed)
    );
    let mut version = sealed.to_vec();
    version[0] = 9;
    assert_eq!(
        pin_unlock::open(PIN, &version, LABEL).err(),
        Some(OpenError::Malformed)
    );
    let mut flipped = sealed.to_vec();
    flipped[SEALED_LEN - 1] ^= 1;
    assert_eq!(
        pin_unlock::open(PIN, &flipped, LABEL).err(),
        Some(OpenError::Wrong)
    );
}

#[test]
fn the_seal_holds_neither_the_pin_nor_the_secret_in_the_clear() {
    let sealed = pin_unlock::seal(PIN, &secret(), LABEL).unwrap();
    assert!(!sealed.windows(PIN.len()).any(|w| w == PIN.as_bytes()));
    assert!(!sealed.windows(8).any(|w| w == [7u8; 8]));
    // Two seals of the same secret and PIN share no salt or nonce.
    let again = pin_unlock::seal(PIN, &secret(), LABEL).unwrap();
    assert_ne!(sealed[1..29], again[1..29]);
}

/// What a build from before four-digit PINs reads: 77 bytes, version 1. Such a build keeps a seal
/// it can't read and counts nothing.
#[test]
fn a_six_digit_seal_is_as_older_builds_read_it_and_a_four_digit_one_is_not() {
    let six = pin_unlock::seal(PIN, &secret(), LABEL).unwrap();
    assert_eq!((six.len(), six[0]), (77, 1));
    assert_eq!(pin_unlock::seal_digits(&six), Some(6));
    let four = pin_unlock::seal(SHORT, &secret(), LABEL).unwrap();
    assert_eq!((four.len(), four[0], four[1]), (78, 2, 4));
    assert_eq!(pin_unlock::seal_digits(&four), Some(4));
}

/// Seals made by another implementation from the written format alone: what wallets already hold
/// opens for as long as this passes.
#[test]
fn seals_from_the_written_format_open() {
    const SIX: &str = "01000102030405060708090a0b0c0d0e0f202122232425262728292a2b\
        36f866dd65a2edfd7cf3dc5dcf79986df1b5b2abef173f45bfb71b1c2d2ee10ba29a88dce69b2da476bc369ff939c143";
    const FOUR: &str = "0204000102030405060708090a0b0c0d0e0f202122232425262728292a2b\
        7036ef254d178e9ee9393ae708af30ea2d274a4970de91865007989355ee9a0a5f19db8ed4a65fc8a30b2e18a9f1ef86";
    for (pin, sealed) in [(PIN, SIX), (SHORT, FOUR)] {
        let sealed = hex::decode(sealed).unwrap();
        assert_eq!(pin_unlock::seal_digits(&sealed), Some(pin.len()));
        assert_eq!(
            pin_unlock::open(pin, &sealed, LABEL).unwrap().bytes(),
            secret().bytes()
        );
    }
}

#[test]
fn a_four_digit_seal_opens_only_with_its_pin_label_and_length() {
    let sealed = pin_unlock::seal(SHORT, &secret(), LABEL).unwrap();
    assert_eq!(
        pin_unlock::open(SHORT, &sealed, LABEL).unwrap().bytes(),
        secret().bytes()
    );
    for (pin, label) in [
        (SHORT_OTHER, LABEL),
        (SHORT, "dw-pin-ffeeddccbbaa99887766554433221100"),
    ] {
        assert_eq!(
            pin_unlock::open(pin, &sealed, label).err(),
            Some(OpenError::Wrong)
        );
    }
    // A length no PIN has, or six (which has its own version), is not a seal of this build's.
    for digits in [0, 5, 6, 8] {
        let mut other = sealed.to_vec();
        other[1] = digits;
        assert_eq!(pin_unlock::seal_digits(&other), None, "{digits}");
        assert_eq!(
            pin_unlock::open(SHORT, &other, LABEL).err(),
            Some(OpenError::Malformed)
        );
    }
    // Rewritten as a six-digit seal, it says six and opens with nothing.
    let mut six = sealed.to_vec();
    six.remove(1);
    six[0] = 1;
    assert_eq!(pin_unlock::seal_digits(&six), Some(6));
    assert_eq!(
        pin_unlock::open(SHORT, &six, LABEL).err(),
        Some(OpenError::Wrong)
    );
}

#[test]
fn only_six_or_four_digits_are_a_pin() {
    assert!(pin_unlock::well_formed("012345"));
    assert!(pin_unlock::well_formed("0123"));
    for bad in [
        "12345",
        "1234567",
        "123",
        "12345a",
        "123a",
        "١٢٣٤٥٦",
        "١٢",
        "",
    ] {
        assert!(!pin_unlock::well_formed(bad), "{bad}");
    }
}

// ---------------------------------------------------------------- the attempt record

#[test]
fn the_record_round_trips_and_refuses_what_it_did_not_write() {
    let record = AttemptRecord {
        failures: 4,
        last: Some(BootInstant {
            clock: [0x83; 16],
            since_boot_ms: 123_456,
        }),
    };
    assert_eq!(AttemptRecord::decode(&record.encode()), Some(record));
    let on_boot = AttemptRecord {
        failures: 4,
        last: Some(BootInstant::boot(123_456)),
    };
    assert_eq!(AttemptRecord::decode(&on_boot.encode()), Some(on_boot));
    assert_eq!(
        AttemptRecord::decode(&AttemptRecord::default().encode()),
        Some(AttemptRecord::default())
    );
    assert_eq!(AttemptRecord::decode(&record.encode()[..20]), None);
    let mut version = record.encode().to_vec();
    version[0] = 3;
    assert_eq!(AttemptRecord::decode(&version), None);
}

#[test]
fn a_record_written_with_a_boot_id_reads_as_a_boot_clock_reading() {
    // Version 1: version ‖ failures ‖ has-last ‖ boot id ‖ ms since boot.
    let mut v1 = vec![1u8];
    v1.extend_from_slice(&5u32.to_be_bytes());
    v1.push(1);
    v1.extend_from_slice(&[0x3c; 16]);
    v1.extend_from_slice(&7_000_000u64.to_be_bytes());
    assert_eq!(v1.len(), RECORD_LEN);
    let record = AttemptRecord::decode(&v1).unwrap();
    assert_eq!(
        record,
        AttemptRecord {
            failures: 5,
            last: Some(BootInstant::boot(7_000_000)),
        }
    );
    let wait = dw_vault::throttle_wait_secs(5);
    // The same boot, 100 s on; and a reboot since: from boot, never less.
    assert_eq!(record.wait_secs(BootInstant::boot(7_100_000)), wait - 100);
    assert_eq!(record.wait_secs(BootInstant::boot(40_000)), wait - 40);
    assert_eq!(record.anchored(BootInstant::boot(40_000)), None);
}

#[test]
fn the_record_is_bound_to_the_install_mark() {
    let record = AttemptRecord {
        failures: 2,
        last: None,
    }
    .encode();
    let (mark, other) = ([5u8; MARK_LEN], [6u8; MARK_LEN]);
    let stored = pin_unlock::bind_record(&record, &mark);
    assert_eq!(stored.len(), RECORD_LEN + MARK_LEN);
    assert_eq!(pin_unlock::unbind_record(&stored, &mark), Some(&record[..]));
    assert_eq!(pin_unlock::unbind_record(&stored, &other), None);
    // Written before the mark existed: taken as it is.
    assert_eq!(pin_unlock::unbind_record(&record, &mark), Some(&record[..]));
    for len in [0, RECORD_LEN - 1, RECORD_LEN + 1, RECORD_LEN + MARK_LEN + 1] {
        assert_eq!(
            pin_unlock::unbind_record(&vec![1u8; len], &mark),
            None,
            "{len}"
        );
    }
}

#[test]
fn a_wait_runs_on_the_boot_clock_and_a_reboot_restarts_it() {
    let at = BootInstant::boot(1_000_000);
    let record = AttemptRecord {
        failures: 3,
        last: Some(at),
    };
    assert_eq!(record.wait_secs(at), 60);
    let later = |ms: u64| BootInstant {
        since_boot_ms: 1_000_000 + ms,
        ..at
    };
    assert_eq!(record.wait_secs(later(30_000)), 30);
    assert_eq!(record.wait_secs(later(60_000)), 0);
    // A boot clock read before the failure (it never runs back) waits the whole time.
    assert_eq!(
        record.wait_secs(BootInstant {
            since_boot_ms: 1,
            ..at
        }),
        60
    );
    // A reboot with a short uptime (the clock behind the failure): the wait counts from boot,
    // 10 s up, 50 s to go, never less.
    assert_eq!(record.wait_secs(BootInstant::boot(10_000)), 50);
    // A reboot with a long uptime (the clock past the failure again): only the time past the
    // failure's reading counts, less than has passed since it.
    assert_eq!(record.wait_secs(BootInstant::boot(1_000_000 + 20_000)), 40);
    // The vault throttle's schedule: free until the third failure.
    assert_eq!(
        AttemptRecord {
            failures: 2,
            last: Some(at)
        }
        .wait_secs(at),
        0
    );
    assert_eq!(
        AttemptRecord {
            failures: 4,
            last: Some(at)
        }
        .wait_secs(at),
        360
    );
}

// ---------------------------------------------------------------- the attempt gate

#[test]
fn an_attempt_is_counted_before_the_pin_is_tried() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    *items.crash_on_seal.borrow_mut() = true;
    assert!(matches!(
        attempt(&items, &clock, PIN),
        Err(PinRefusal::Store(_))
    ));
    // The process ended between the write and the try: the attempt stays counted.
    assert_eq!(items.record().failures, 1);
}

#[test]
fn a_right_pin_releases_the_secret_and_resets_the_count() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    assert_eq!(
        attempt(&items, &clock, OTHER).err(),
        Some(PinRefusal::Wrong { attempts_left: 9 })
    );
    assert_eq!(
        attempt(&items, &clock, OTHER).err(),
        Some(PinRefusal::Wrong { attempts_left: 8 })
    );
    assert_eq!(
        attempt(&items, &clock, PIN).unwrap().bytes(),
        secret().bytes()
    );
    assert_eq!(items.record(), AttemptRecord::default());
}

#[test]
fn a_pin_of_another_length_than_the_wallets_counts_nothing_under_either_cap() {
    for cap in [Cap::Destroys, Cap::Waits] {
        for (pin, typed, digits) in [(PIN, SHORT, 6), (SHORT, PIN, 4)] {
            let items = MemItems::sealed(pin);
            let clock = FakeClock::new();
            for _ in 0..PIN_MAX_ATTEMPTS {
                assert_eq!(
                    pin_unlock::attempt(&items, &*clock, typed, LABEL, cap).err(),
                    Some(PinRefusal::Length { digits })
                );
            }
            assert_eq!(items.record().failures, 0);
            assert!(pin_unlock::attempt(&items, &*clock, pin, LABEL, cap).is_ok());
        }
    }
}

/// Someone with the phone, trying a PIN the moment each wait ends, for ten years.
#[test]
fn the_waits_bound_guesses_at_a_four_digit_pin_that_is_never_destroyed() {
    const DAY: u64 = 86_400;
    let items = MemItems::sealed(SHORT);
    let clock = FakeClock::new();
    let (mut elapsed, mut tries, mut first_year) = (0, 0u32, 0);
    while elapsed < 3_650 * DAY {
        match attempt_waiting(&items, &clock, SHORT_OTHER) {
            Err(PinRefusal::Wrong { .. }) => tries += 1,
            Err(PinRefusal::Wait { secs }) => {
                elapsed += secs;
                clock.advance_secs(secs);
            }
            other => panic!("{other:?}"),
        }
        if elapsed < 365 * DAY {
            first_year = tries;
        }
    }
    assert!(first_year <= 20, "{first_year} tries in a year");
    assert!(tries <= 125, "{tries} tries in ten years, of 10,000 PINs");
    assert!(!*items.destroyed.borrow());
}

#[test]
fn a_wait_counts_nothing_and_no_restart_or_clock_skips_it() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    for _ in 0..3 {
        assert!(matches!(
            attempt(&items, &clock, OTHER),
            Err(PinRefusal::Wrong { .. })
        ));
    }
    let before = items.record();
    // Even the right PIN is not tried during the wait, and nothing is counted.
    assert_eq!(
        attempt(&items, &clock, PIN).err(),
        Some(PinRefusal::Wait { secs: 60 })
    );
    assert_eq!(items.record(), before);
    // A restart reads the same record: the same wait.
    let restarted = MemItems::default();
    *restarted.seal.borrow_mut() = items.seal.borrow().clone();
    *restarted.record.borrow_mut() = items.record.borrow().clone();
    assert_eq!(
        attempt(&restarted, &clock, PIN).err(),
        Some(PinRefusal::Wait { secs: 60 })
    );
    // A reboot 20 s in restarts the wait from boot.
    clock.reboot(20);
    assert_eq!(
        attempt(&items, &clock, PIN).err(),
        Some(PinRefusal::Wait { secs: 40 })
    );
    clock.advance_secs(40);
    assert!(attempt(&items, &clock, PIN).is_ok());
}

#[test]
fn the_last_attempt_destroys_both_items() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        match attempt(&items, &clock, OTHER) {
            Err(PinRefusal::Wrong { attempts_left }) => {
                assert_eq!(attempts_left, PIN_MAX_ATTEMPTS - n)
            }
            other => panic!("attempt {n}: {other:?}"),
        }
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(
        attempt(&items, &clock, OTHER).err(),
        Some(PinRefusal::Destroyed)
    );
    assert!(*items.destroyed.borrow());
    assert!(items.seal.borrow().is_none() && items.record.borrow().is_none());
    // The right PIN opens nothing any more.
    assert_eq!(
        attempt(&items, &clock, PIN).err(),
        Some(PinRefusal::Destroyed)
    );
}

#[test]
fn a_removed_record_leaves_three_attempts() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    *items.record.borrow_mut() = None;
    // Read as seven failures just now: the wait for the eighth runs first.
    assert!(matches!(
        attempt(&items, &clock, OTHER),
        Err(PinRefusal::Wait { .. })
    ));
    // Written back: the wait runs from the first read, not from every one.
    assert_eq!(items.record().failures, PIN_MAX_ATTEMPTS - 3);
    clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 3));
    assert_eq!(
        attempt(&items, &clock, OTHER).err(),
        Some(PinRefusal::Wrong { attempts_left: 2 })
    );
    *items.record.borrow_mut() = Some(vec![0xff; 3]);
    assert!(matches!(
        attempt(&items, &clock, OTHER),
        Err(PinRefusal::Wait { .. })
    ));
    clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 3));
    assert_eq!(
        attempt(&items, &clock, PIN)
            .map(|s| s.bytes().to_vec())
            .ok(),
        Some(secret().bytes().to_vec())
    );
}

#[test]
fn a_seal_this_build_cannot_read_is_kept_and_counts_nothing_under_either_cap() {
    let clock = FakeClock::new();
    for damage in [
        |seal: &mut Vec<u8>| seal.truncate(SEALED_LEN - 1),
        // A seal a newer build wrote: a later version byte.
        |seal: &mut Vec<u8>| seal[0] = 3,
    ] {
        for cap in [Cap::Destroys, Cap::Waits] {
            let items = MemItems::sealed(PIN);
            damage(items.seal.borrow_mut().as_mut().unwrap());
            let before = items.seal.borrow().clone();
            assert!(matches!(
                pin_unlock::attempt(&items, &*clock, PIN, LABEL, cap),
                Err(PinRefusal::Store(DeviceStoreError::Failed(_)))
            ));
            assert!(!*items.destroyed.borrow(), "{cap:?}");
            assert_eq!(*items.seal.borrow(), before);
            assert_eq!(items.record().failures, 0);
        }
    }
}

#[test]
fn a_missing_seal_deletes_nothing_counts_nothing_and_is_destroyed_only_when_backed_up() {
    for (cap, refusal) in [
        (Cap::Destroys, PinRefusal::Destroyed),
        (Cap::Waits, PinRefusal::Invalidated),
    ] {
        let items = MemItems::sealed(PIN);
        let clock = FakeClock::new();
        *items.seal.borrow_mut() = None;
        assert_eq!(
            pin_unlock::attempt(&items, &*clock, PIN, LABEL, cap).err(),
            Some(refusal)
        );
        assert!(!*items.destroyed.borrow());
        assert_eq!(items.record().failures, 0);
    }
}

#[test]
fn a_store_that_says_lost_while_it_holds_the_seal_is_a_store_failure_not_a_destroyed_pin() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    *items.seal_reads_lost.borrow_mut() = true;
    assert!(matches!(
        attempt(&items, &clock, PIN),
        Err(PinRefusal::Store(DeviceStoreError::Failed(_)))
    ));
    assert!(!*items.destroyed.borrow());
    assert!(items.seal.borrow().is_some());
    *items.seal_reads_lost.borrow_mut() = false;
    assert_eq!(
        attempt(&items, &clock, PIN)
            .map(|s| s.bytes().to_vec())
            .ok(),
        Some(secret().bytes().to_vec())
    );
}

#[test]
fn a_seal_no_pin_can_open_says_so_even_during_a_wait() {
    for (cap, gone) in [
        (Cap::Destroys, false),
        (Cap::Waits, false),
        (Cap::Waits, true),
    ] {
        let items = MemItems::sealed(PIN);
        let clock = FakeClock::new();
        for _ in 0..4 {
            clock.advance_secs(86_400);
            pin_unlock::attempt(&items, &*clock, OTHER, LABEL, cap).unwrap_err();
        }
        assert!(matches!(
            pin_unlock::attempt(&items, &*clock, PIN, LABEL, cap),
            Err(PinRefusal::Wait { .. })
        ));
        if gone {
            *items.seal.borrow_mut() = None;
        } else {
            *items.seal_key.borrow_mut() = Some(DeviceKeyState::Invalidated);
        }
        assert_eq!(
            pin_unlock::attempt(&items, &*clock, PIN, LABEL, cap).err(),
            Some(PinRefusal::Invalidated),
            "{cap:?} gone={gone}"
        );
        assert_eq!(items.record().failures, 4);
    }
}

#[test]
fn an_invalidated_seal_key_says_so_and_deletes_nothing() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    *items.seal_key.borrow_mut() = Some(DeviceKeyState::Invalidated);
    for _ in 0..PIN_MAX_ATTEMPTS + 2 {
        assert_eq!(
            attempt(&items, &clock, OTHER).err(),
            Some(PinRefusal::Invalidated)
        );
    }
    // No attempt counted: the cap never comes.
    let failures = items
        .record
        .borrow()
        .as_ref()
        .map_or(0, |b| AttemptRecord::decode(b).unwrap().failures);
    assert_eq!(failures, 0);
    assert!(!*items.destroyed.borrow());
    assert!(items.seal.borrow().is_some());
}

#[test]
fn a_wallet_not_backed_up_never_loses_its_pin_and_waits_the_longest_wait_past_the_cap() {
    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    let longest = dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 1);
    for n in 1..=PIN_MAX_ATTEMPTS + 5 {
        clock.advance_secs(longest);
        match attempt_waiting(&items, &clock, OTHER) {
            Err(PinRefusal::Wrong { attempts_left }) => {
                assert_eq!(attempts_left, u32::MAX, "attempt {n}")
            }
            other => panic!("attempt {n}: {other:?}"),
        }
        assert!(!*items.destroyed.borrow());
        assert!(items.record().failures < PIN_MAX_ATTEMPTS);
    }
    // Past the cap every attempt waits the longest wait, no longer.
    assert_eq!(items.record().wait_secs(clock.now().unwrap()), longest);
    assert!(matches!(
        attempt_waiting(&items, &clock, PIN),
        Err(PinRefusal::Wait { .. })
    ));
    clock.advance_secs(longest);
    assert_eq!(
        attempt_waiting(&items, &clock, PIN)
            .map(|s| s.bytes().to_vec())
            .ok(),
        Some(secret().bytes().to_vec())
    );
    // A record left at the cap by a backed-up time reads as the longest wait, never destroyed.
    let items = MemItems::sealed(PIN);
    items
        .write_record(
            &AttemptRecord {
                failures: PIN_MAX_ATTEMPTS,
                last: Some(clock.now().unwrap()),
            }
            .encode(),
        )
        .unwrap();
    assert!(
        matches!(attempt_waiting(&items, &clock, PIN), Err(PinRefusal::Wait { secs }) if secs == longest)
    );
    assert!(!*items.destroyed.borrow());
}

#[test]
fn an_unreadable_boot_clock_waits_on_the_process_clock_and_never_skips_or_freezes_a_wait() {
    let lost = || DeviceStoreError::Failed("clock_gettime".into());
    let process = BootInstant {
        clock: [0x91; 16],
        since_boot_ms: 9,
    };
    assert_eq!(
        pin_unlock::reading(Ok(5_000), || process),
        BootInstant::boot(5_000)
    );
    assert_eq!(pin_unlock::reading(Err(lost()), || process), process);
    // Readings on two clocks count no time toward each other.
    assert_eq!(pin_unlock::elapsed_ms(BootInstant::boot(1_000), process), 0);
    assert_eq!(
        pin_unlock::elapsed_ms(process, BootInstant::boot(10_000_000_000)),
        0
    );

    let items = MemItems::sealed(PIN);
    let clock = FakeClock::new();
    for _ in 0..4 {
        clock.advance_secs(86_400);
        assert!(matches!(
            attempt(&items, &clock, OTHER),
            Err(PinRefusal::Wrong { .. })
        ));
    }
    let wait = dw_vault::throttle_wait_secs(4);
    // The boot clock stops answering mid-wait: the wait restarts once, in full, on the process
    // clock, and the record is anchored there, so it counts down and ends.
    clock.advance_secs(wait / 2);
    clock.switch(process);
    assert_eq!(
        attempt(&items, &clock, PIN).err(),
        Some(PinRefusal::Wait { secs: wait })
    );
    assert_eq!(items.record().last, Some(process));
    assert_eq!(items.record().failures, 4);
    clock.switch(BootInstant {
        since_boot_ms: process.since_boot_ms + wait * 1000 / 2,
        ..process
    });
    assert_eq!(
        attempt(&items, &clock, PIN).err(),
        Some(PinRefusal::Wait { secs: wait / 2 })
    );
    // The boot clock answers again: once more in full, then it ends on the boot clock.
    clock.switch(BootInstant::boot(50_000_000));
    assert_eq!(
        attempt(&items, &clock, PIN).err(),
        Some(PinRefusal::Wait { secs: wait })
    );
    clock.advance_secs(wait);
    assert_eq!(
        attempt(&items, &clock, PIN).unwrap().bytes(),
        secret().bytes()
    );
}

/// A boot clock that moves on by a millisecond at every read.
struct TickingClock(Mutex<u64>);

impl BootClock for TickingClock {
    fn now(&self) -> Result<BootInstant, DeviceStoreError> {
        let mut ms = self.0.lock().unwrap();
        *ms += 1;
        Ok(BootInstant::boot(*ms))
    }
}

#[test]
fn a_restarted_wait_is_reckoned_at_the_reading_it_was_anchored_to() {
    let clock = TickingClock(Mutex::new(50_000_000));
    // A record on another clock: anchored and restarted, never skipped by a later reading.
    let items = MemItems::sealed(PIN);
    items
        .write_record(
            &AttemptRecord {
                failures: 4,
                last: Some(BootInstant {
                    clock: [0x91; 16],
                    since_boot_ms: 5,
                }),
            }
            .encode(),
        )
        .unwrap();
    let wait = dw_vault::throttle_wait_secs(4);
    assert_eq!(
        pin_unlock::attempt(&items, &clock, PIN, LABEL, Cap::Destroys).err(),
        Some(PinRefusal::Wait { secs: wait })
    );
    // A record gone while the seal exists (a restored backup): its tampered wait, in full.
    let items = MemItems::sealed(PIN);
    *items.record.borrow_mut() = None;
    let tampered = dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 3);
    assert_eq!(
        pin_unlock::attempt(&items, &clock, PIN, LABEL, Cap::Destroys).err(),
        Some(PinRefusal::Wait { secs: tampered })
    );
}

#[test]
fn the_system_boot_clock_always_answers_for_pin_waits() {
    use pin_unlock::SystemBootClock;
    assert!(BootClock::now(&SystemBootClock).is_ok());
}

// ---------------------------------------------------------------- the commands

fn prompt() -> Value {
    json!({ "title": "Unlock wallet", "subtitle": null, "cancel": "Cancel" })
}

fn phone(store: &Arc<FakeStore>, clock: &Arc<FakeClock>) -> Demo {
    let demo = Demo::new();
    demo.open();
    let state = demo.handle().state::<AppState>();
    state.device.install(Arc::clone(store) as _);
    state.device.install_clock(Arc::clone(clock) as _);
    demo
}

/// A phone with a PIN wallet holding one wallet, left locked.
/// A PIN wallet whose recovery phrase counts as backed up: its tenth wrong PIN destroys.
fn pin_wallet(store: &Arc<FakeStore>, clock: &Arc<FakeClock>) -> (Demo, String, String) {
    pin_wallet_backed_up(store, clock, true)
}

fn pin_wallet_backed_up(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
    backed_up: bool,
) -> (Demo, String, String) {
    let demo = phone(store, clock);
    let status = demo.ok("create_vault_with_pin", json!({ "pin": PIN }));
    assert_eq!(status["state"], "unlocked", "{status}");
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet = created["walletId"].as_str().unwrap();
    let mnemonic = created["mnemonic"].as_str().unwrap();
    // A vault made here takes no earlier list: its new wallet waits for its check.
    let facts = demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    assert_eq!(facts, json!([{ "walletId": wallet, "state": "pending" }]));
    if backed_up {
        back_up(&demo, wallet, mnemonic);
    }
    let state = if backed_up { "verified" } else { "pending" };
    let facts = demo.ok("phrase_backups", json!({}));
    assert_eq!(facts, json!([{ "walletId": wallet, "state": state }]));
    demo.ok("lock", json!({}));
    (
        demo,
        created["walletId"].as_str().unwrap().to_owned(),
        created["mnemonic"].as_str().unwrap().to_owned(),
    )
}

/// Shows `wallet`'s phrase with the PIN and answers its check: the only way, with a restore, that
/// a phrase counts as backed up.
fn back_up(demo: &Demo, wallet: &str, mnemonic: &str) {
    let grant = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "pin", "pin": PIN } }),
    );
    let revealed = demo.ok(
        "reveal_mnemonic",
        json!({ "walletId": wallet, "grantId": grant["id"] }),
    );
    let words: Vec<&str> = mnemonic.split(' ').collect();
    let answers: Vec<&str> = revealed["check"]["positions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| words[p.as_u64().unwrap() as usize])
        .collect();
    demo.ok(
        "confirm_phrase_backup",
        json!({ "ticket": revealed["check"]["ticket"], "words": answers }),
    );
}

fn unlock_pin(demo: &Demo, pin: &str) -> Result<Value, Value> {
    demo.call("unlock_with_pin", by_pin(pin))
}

/// What an unlock with `pin` is asked with.
fn by_pin(pin: &str) -> Value {
    json!({ "pin": pin, "mixingOnly": false })
}

fn code(e: &Value) -> &str {
    e["code"].as_str().unwrap_or_default()
}

#[test]
fn a_pin_wallet_unlocks_with_its_pin_and_takes_no_typed_passphrase() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (status["pin"].clone(), status["protected"].clone()),
        (json!(true), json!(true)),
        "{status}"
    );
    assert_eq!(status["keyLost"], false);
    // Neither a typed passphrase nor the device lock is tried, and neither counts.
    demo.err("unlock", json!({ "passphrase": PIN }), "app.pin_required");
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_required",
    );
    assert_eq!(store.prompt_count(), 0, "no prompt for a PIN wallet");
    assert_eq!(
        status["pinAttemptsLeft"],
        Value::Null,
        "no count before a wrong PIN"
    );
    // U4: the count from the first wrong PIN, in the refusal and in the status.
    let e = unlock_pin(&demo, OTHER).unwrap_err();
    assert_eq!(code(&e), "app.pin_wrong");
    assert_eq!(
        e["data"]["attemptsLeft"],
        json!(PIN_MAX_ATTEMPTS - 1),
        "{e}"
    );
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pinAttemptsLeft"],
        json!(PIN_MAX_ATTEMPTS - 1)
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

#[test]
fn a_new_pin_is_six_or_four_digits() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    for bad in ["12345", "123", "123a", ""] {
        demo.err(
            "create_vault_with_pin",
            json!({ "pin": bad }),
            "app.pin_rejected",
        );
    }
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "noVault");
}

fn pin_length(demo: &Demo) -> Value {
    demo.ok("device_unlock_status", json!({}))["pinLength"].clone()
}

#[test]
fn a_four_digit_wallet_says_its_length_while_locked_and_counts_only_four_digit_tries() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_pin", json!({ "pin": SHORT }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.ok("lock", json!({}));
    assert_eq!(pin_length(&demo), 4);
    // Six digits can never be this PIN: refused, never counted.
    for _ in 0..4 {
        assert_eq!(
            code(&unlock_pin(&demo, PIN).unwrap_err()),
            "app.pin_rejected"
        );
    }
    for _ in 0..3 {
        assert_eq!(
            code(&unlock_pin(&demo, SHORT_OTHER).unwrap_err()),
            "app.pin_wrong"
        );
    }
    assert_eq!(code(&unlock_pin(&demo, SHORT).unwrap_err()), "app.pin_wait");
    clock.advance_secs(60);
    assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
    // A new PIN of either length after the phrase; the length follows.
    demo.ok(
        "recover_with_pin",
        json!({ "walletId": created["walletId"], "mnemonic": created["mnemonic"], "bip39Passphrase": "", "pin": PIN }),
    );
    assert_eq!(pin_length(&demo), 6);
}

#[test]
fn change_pin_moves_between_the_lengths_and_the_status_follows() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    demo.behind_lock_gate();
    assert_eq!(pin_length(&demo), 6);
    demo.err(
        "change_pin",
        json!({ "oldPin": SHORT, "newPin": SHORT }),
        "app.pin_rejected",
    );
    for (old, new, digits) in [
        (PIN, SHORT, 4),
        (SHORT, SHORT_OTHER, 4),
        (SHORT_OTHER, PIN, 6),
    ] {
        let status = demo.ok("change_pin", json!({ "oldPin": old, "newPin": new }));
        assert_eq!(status["pinLength"], digits, "{status}");
        assert_eq!(unlock_pin(&demo, new).unwrap()["state"], "unlocked");
        demo.ok("lock", json!({}));
        assert_eq!(pin_length(&demo), digits);
    }
}

/// A change the store refuses leaves the old PIN, and the status its length.
#[test]
fn a_refused_change_keeps_the_old_length() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    assert_eq!(pin_length(&demo), 6);
    *store.no_bound_hardware.lock().unwrap() = true;
    demo.call("change_pin", json!({ "oldPin": PIN, "newPin": SHORT }))
        .unwrap_err();
    *store.no_bound_hardware.lock().unwrap() = false;
    assert_eq!(pin_length(&demo), 6);
    clock.advance_secs(86_400);
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

#[test]
fn a_length_that_cannot_be_read_is_left_out_and_read_again() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    store.bound_failures.lock().unwrap().push_back((
        "dw-pin-".into(),
        DeviceStoreError::Failed("the store is busy".into()),
    ));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(status.get("pinLength"), None, "{status}");
    assert_eq!(pin_length(&demo), 6);
}

/// Runs `create_pin_vault` as a native importer does: holding the change lock, with no command.
fn create_natively(demo: &Demo, pin: &str) -> Result<(), crate::error::AppError> {
    let state = demo.handle().state::<AppState>();
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let _changes = state.device.changes().await;
        crate::api::vault::create_pin_vault(&state, &session, Zeroizing::new(pin.to_owned()))
            .await
            .map(drop)
    })
}

/// The commands that make a phone's or a computer's vault.
fn vault_makers() -> [(&'static str, Value); 3] {
    [
        ("create_vault_with_pin", json!({ "pin": SHORT })),
        ("create_vault_with_device", json!({ "prompt": prompt() })),
        ("create_vault", json!({ "passphrase": "typed" })),
    ]
}

/// The vault's file landed and the call failed all the same, as when the process ends right after
/// it: the backup record is already there.
#[test]
fn a_backup_record_is_saved_before_the_vault_on_every_path() {
    let fresh = || {
        let demo = phone(&FakeStore::new(), &FakeClock::new());
        let record = backup_record(&demo);
        assert!(!record.exists());
        dw_vault::fault::arm(
            &record.parent().unwrap().join(dw_vault::VAULT_DIR),
            dw_vault::fault::Fault::DirSync,
        );
        (demo, record)
    };
    let marked = |record: &std::path::Path| {
        crate::phrase_backup::read(record.parent().unwrap())
            .unwrap()
            .migrated
    };
    for (command, args) in vault_makers() {
        let (demo, record) = fresh();
        demo.err(command, args, "storage");
        assert!(marked(&record), "{command}");
    }
    let (demo, record) = fresh();
    assert_eq!(
        create_natively(&demo, SHORT).unwrap_err().code_str(),
        "storage"
    );
    assert!(marked(&record), "create_pin_vault");
    // That vault takes no other change until the app is opened again, and then opens with its PIN.
    assert_eq!(
        create_natively(&demo, SHORT).unwrap_err().code_str(),
        "app.device_unlock_restart"
    );
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(
        create_natively(&demo, SHORT).unwrap_err().code_str(),
        "vault.already_exists"
    );
    assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
}

#[test]
fn a_native_importers_vault_is_not_created_when_its_backup_record_cannot_be_saved() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let e = with_record_failing(&demo, || create_natively(&demo, SHORT)).unwrap_err();
    assert_eq!(e.code_str(), "storage");
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "noVault");
    assert!(store.entries.lock().unwrap().is_empty());
    create_natively(&demo, SHORT).unwrap();
}

/// A pad must complete for either length once no PIN can open the seal, or the user never hears why
/// nor is offered a new one.
#[test]
fn a_pin_the_store_invalidated_still_takes_an_entry_that_says_so_whatever_its_length() {
    for pin in [PIN, SHORT] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        demo.ok("create_vault_with_pin", json!({ "pin": pin }));
        demo.ok("create_wallet", json!({ "wordCount": 12 }));
        demo.ok(
            "set_pin_biometric",
            json!({ "pin": pin, "on": true, "prompt": prompt() }),
        );
        demo.ok("lock", json!({}));
        let seal = pin_entries(&store)
            .into_iter()
            .find(|l| l.starts_with("dw-pin-"))
            .unwrap();
        store.invalidated.lock().unwrap().push(seal);
        let status = demo.ok("device_unlock_status", json!({}));
        assert_eq!(
            (&status["pinLength"], &status["keyLost"]),
            (&json!(4), &json!(false)),
            "{status}"
        );
        assert_eq!(
            code(&unlock_pin(&demo, SHORT_OTHER).unwrap_err()),
            "app.pin_invalidated"
        );
    }
}

/// The length a status gives when no PIN can open the seal: the shortest while a new PIN can still
/// be set, none once only the phrase is left.
#[test]
fn a_dead_seal_reports_the_shortest_length_or_none_under_either_cap() {
    for (backed_up, gone, length) in [
        (true, false, json!(4)),
        (false, false, json!(4)),
        (false, true, json!(4)),
        (true, true, Value::Null),
    ] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, seal) = pin_wallet_with_biometric(&store, &clock, backed_up);
        if gone {
            store.entries.lock().unwrap().remove(&seal);
        } else {
            store.invalidated.lock().unwrap().push(seal);
        }
        let status = demo.ok("device_unlock_status", json!({}));
        assert_eq!(status["pinLength"], length, "{backed_up} {gone}: {status}");
        assert_eq!(status["keyLost"], backed_up && gone, "{status}");
    }
}

/// The path a native importer takes: the vault and its wallet, with no command and so no renderer
/// in between, and a phrase the user never typed never counts as backed up.
#[test]
fn a_native_importer_makes_the_vault_with_the_old_pin_and_its_wallet_keeps_the_waits() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let state = demo.handle().state::<AppState>();
    let pin = |pin: &str| Zeroizing::new(pin.to_owned());
    let wallet = tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let _changes = state.device.changes().await;
        let create = |digits| crate::api::vault::create_pin_vault(&state, &session, pin(digits));
        let refused = create("12345").await.unwrap_err();
        assert_eq!(refused.code_str(), "app.pin_rejected");
        create(SHORT).await.unwrap();
        let again = create(SHORT).await.unwrap_err();
        assert_eq!(again.code_str(), "vault.already_exists");
        let phrase =
            dw_vault::mnemonic::generate(12, dw_vault::mnemonic::Language::English).unwrap();
        // Recorded first, as `import_wallet` does: a wallet never stands without its record.
        let id = crate::api::wallets::wallet_id_of(&session, &phrase, &Zeroizing::default(), false)
            .await
            .unwrap()
            .unwrap();
        let limit = crate::api::vault::adding_wallet(&state, &session)
            .await
            .unwrap();
        crate::phrase_backup::importing(session.data_dir(), &id, &limit).unwrap();
        let options = dw_engine::ImportOptions::default();
        let added = session.import_wallet(phrase, Zeroizing::default(), options);
        assert_eq!(added.await.unwrap().to_string(), id);
        let facts = crate::phrase_backup::read(session.data_dir()).unwrap();
        assert_eq!(
            facts.wallets.get(&id),
            Some(&crate::phrase_backup::PhraseBackup::Pending)
        );
        id
    });
    assert_eq!(
        demo.ok("phrase_backups", json!({})),
        json!([{ "walletId": wallet, "state": "pending" }])
    );
    demo.ok("lock", json!({}));
    assert_eq!(pin_length(&demo), 4);
    for _ in 0..PIN_MAX_ATTEMPTS + 2 {
        clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS));
        assert_eq!(
            code(&unlock_pin(&demo, SHORT_OTHER).unwrap_err()),
            "app.pin_wrong"
        );
    }
    clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS));
    assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
}

#[test]
fn wrong_pins_wait_then_destroy_and_the_phrase_restores() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet(&store, &clock);
    demo.behind_lock_gate();
    let pools = json!({ "walletId": wallet, "pools": { "shielded": 1, "platform": 2 } });
    demo.ok("set_home_pools", pools);
    for _ in 0..3 {
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong"
        );
    }
    let e = unlock_pin(&demo, PIN).unwrap_err();
    assert_eq!(code(&e), "app.pin_wait");
    assert_eq!(e["data"], json!({ "kind": "retryAfter", "secs": 60 }));
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pinWaitSecs"],
        60
    );
    // A boot clock that moved back (a reboot 5 s ago) does not shorten it.
    clock.reboot(5);
    assert_eq!(unlock_pin(&demo, PIN).unwrap_err()["data"]["secs"], 55);
    for n in 4..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        let e = unlock_pin(&demo, OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
        assert_eq!(
            e["data"]["attemptsLeft"],
            json!(PIN_MAX_ATTEMPTS - n),
            "attempt {n}"
        );
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (status["pin"].clone(), status["keyLost"].clone()),
        (json!(true), json!(true)),
        "{status}"
    );
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.pin_destroyed"
    );
    // Restore with the recovery phrase onto a new PIN.
    let recovered = demo.ok(
        "recover_with_pin",
        json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "pin": OTHER }),
    );
    assert_eq!(recovered["status"]["state"], "unlocked", "{recovered}");
    assert_eq!(
        demo.ok("home_pools", json!({ "walletId": wallet })),
        json!({ "shielded": null, "platform": null })
    );
    demo.ok("lock", json!({}));
    assert_eq!(unlock_pin(&demo, OTHER).unwrap()["state"], "unlocked");
}

#[test]
fn a_seal_that_cannot_be_read_counts_nothing_and_wrong_pins_count() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    // The seal is read before the attempt counts: a failed read tried no PIN.
    store.bound_failures.lock().unwrap().push_back((
        "dw-pin-".into(),
        DeviceStoreError::Failed("the store is busy".into()),
    ));
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.device_unlock_failed"
    );
    for _ in 0..3 {
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong"
        );
    }
    // Three counted (the failed read none): the wait runs.
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");
}

#[test]
fn change_pin_needs_the_current_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    demo.behind_lock_gate();
    demo.err(
        "change_pin",
        json!({ "oldPin": OTHER, "newPin": "111111" }),
        "app.pin_wrong",
    );
    demo.err(
        "change_pin",
        json!({ "oldPin": PIN, "newPin": "11111" }),
        "app.pin_rejected",
    );
    demo.ok("change_pin", json!({ "oldPin": PIN, "newPin": "111111" }));
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wrong");
    assert_eq!(unlock_pin(&demo, "111111").unwrap()["state"], "unlocked");
}

#[test]
fn a_pin_change_that_went_through_is_not_reported_failed_when_its_status_cannot_be_read() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    demo.behind_lock_gate();
    *store.state_error_after_put_bound.lock().unwrap() =
        Some(DeviceStoreError::Failed("the store is busy".into()));
    assert_eq!(
        demo.ok("change_pin", json!({ "oldPin": PIN, "newPin": "111111" })),
        Value::Null
    );
    *store.state_error.lock().unwrap() = None;
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wrong");
    assert_eq!(unlock_pin(&demo, "111111").unwrap()["state"], "unlocked");
}

#[test]
fn a_set_a_pin_that_went_through_is_not_reported_failed_when_its_status_cannot_be_read() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    *store.state_error_after_put_bound.lock().unwrap() =
        Some(DeviceStoreError::Failed("the store is busy".into()));
    assert_eq!(
        demo.ok(
            "device_to_pin",
            json!({ "newPin": PIN, "prompt": prompt() })
        ),
        Value::Null
    );
    *store.state_error.lock().unwrap() = None;
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_required",
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// After a restart the app asks for the PIN. Only where the passphrase is in force does that lead to it.
#[test]
fn pin_to_passphrase_that_fails_leaves_a_way_in_after_a_restart() {
    for (faults, code, pin_opens) in [
        (&UNDONE[..], "storage", true),
        (&UNCLEAR_OLD[..], "vault.change_unclear", true),
        (&UNCLEAR_NEW[..], "vault.change_unclear", false),
    ] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, ..) = pin_wallet(&store, &clock);
        unlock_pin(&demo, PIN).unwrap();
        let entries = pin_entries(&store);
        fail_vault_writes(&session_dir(&demo).join(dw_vault::VAULT_DIR), faults);
        let change = json!({ "pin": PIN, "newPassphrase": "correct horse battery" });
        demo.err("pin_to_passphrase", change, code);
        assert_eq!(pin_entries(&store), entries, "{faults:?}");
        demo.ok("close_network", json!({}));
        demo.open();
        if pin_opens {
            assert_eq!(unlock_pin(&demo, PIN).expect("PIN")["state"], "unlocked");
        } else {
            let e = unlock_pin(&demo, PIN).expect_err("the passphrase is in force");
            assert_eq!(
                crate::pin_unlock_tests::code(&e),
                "app.device_unlock_not_protected",
                "{e}"
            );
            let status = demo.ok("unlock", json!({ "passphrase": "correct horse battery" }));
            assert_eq!(status["state"], "unlocked");
        }
    }
}

/// The other way round nobody knows the new PIN's secret. Undone, the passphrase opens the wallet at the first
/// try. Unclear, the PIN's entry stays and the app asks for the PIN first, which opens the wallet or leads to
/// the passphrase.
#[test]
fn passphrase_to_pin_that_fails_leaves_a_way_in_after_a_restart() {
    let typed = json!({ "passphrase": "correct horse battery" });
    for (faults, code, pin_opens) in [
        (&UNDONE[..], "storage", false),
        (&UNCLEAR_OLD[..], "vault.change_unclear", false),
        (&UNCLEAR_NEW[..], "vault.change_unclear", true),
    ] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        demo.ok("create_vault", typed.clone());
        fail_vault_writes(&session_dir(&demo).join(dw_vault::VAULT_DIR), faults);
        let change = json!({ "passphrase": "correct horse battery", "newPin": PIN });
        demo.err("passphrase_to_pin", change, code);
        assert_eq!(
            pin_entries(&store).is_empty(),
            code == "storage",
            "{faults:?}"
        );
        demo.ok("close_network", json!({}));
        demo.open();
        if pin_opens {
            assert_eq!(unlock_pin(&demo, PIN).expect("PIN")["state"], "unlocked");
            continue;
        }
        if code != "storage" {
            demo.err("unlock", typed.clone(), "app.pin_required");
            let e = unlock_pin(&demo, PIN).expect_err("the passphrase is in force");
            assert_eq!(
                crate::pin_unlock_tests::code(&e),
                "app.device_unlock_not_protected",
                "{e}"
            );
        }
        assert_eq!(demo.ok("unlock", typed.clone())["state"], "unlocked");
    }
}

/// Before that restart the session still holds the old vault, which refuses the new PIN. Its entry stays all
/// the same: the file may need it.
#[test]
fn a_new_pin_in_doubt_is_not_dropped_before_the_restart() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok(
        "create_vault",
        json!({ "passphrase": "correct horse battery" }),
    );
    let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
    fail_vault_writes(&vault, &UNCLEAR_NEW);
    demo.err(
        "passphrase_to_pin",
        json!({ "passphrase": "correct horse battery", "newPin": PIN }),
        "vault.change_unclear",
    );
    let entries = pin_entries(&store);
    demo.ok("lock", json!({}));
    // Not one try reaches the vault: its count would write the old file back, and start a wait.
    for _ in 0..4 {
        let e = unlock_pin(&demo, PIN).expect_err("this session holds the old vault");
        assert_eq!(code(&e), "app.device_unlock_restart", "{e}");
    }
    assert_eq!(pin_entries(&store), entries);
    demo.behind_lock_gate();
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// A typed passphrase has no entry to keep: the answer alone tells the user which to keep.
#[test]
fn a_typed_change_that_fails_leaves_a_way_in_after_a_restart() {
    for (faults, code, new_opens) in [
        (&UNDONE[..], "storage", false),
        (&UNCLEAR_OLD[..], "vault.change_unclear", false),
        (&UNCLEAR_NEW[..], "vault.change_unclear", true),
    ] {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": "old words" }));
        fail_vault_writes(&session_dir(&demo).join(dw_vault::VAULT_DIR), faults);
        demo.err(
            "change_passphrase",
            json!({ "oldPassphrase": "old words", "newPassphrase": "new words" }),
            code,
        );
        demo.ok("close_network", json!({}));
        demo.open();
        let opens = if new_opens { "new words" } else { "old words" };
        let status = demo.ok("unlock", json!({ "passphrase": opens }));
        assert_eq!(status["state"], "unlocked", "{faults:?}");
    }
}

/// While the first change is in doubt, a second one would name the wrong passphrases to keep, or say that nothing
/// changed: it waits for the restart, after which the first one's answer still holds.
#[test]
fn a_second_change_waits_until_the_first_is_out_of_doubt() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "old words" }));
    let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
    fail_vault_writes(&vault, &UNCLEAR_NEW);
    let change = |new: &str| json!({ "oldPassphrase": "old words", "newPassphrase": new });
    demo.err(
        "change_passphrase",
        change("new words"),
        "vault.change_unclear",
    );
    demo.err(
        "change_passphrase",
        change("third words"),
        "app.device_unlock_restart",
    );
    demo.err(
        "passphrase_to_pin",
        json!({ "passphrase": "old words", "newPin": PIN }),
        "app.device_unlock_restart",
    );
    demo.ok("close_network", json!({}));
    demo.open();
    demo.ok("unlock", json!({ "passphrase": "new words" }));

    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    let grant = || {
        demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": { "kind": "unencrypted" } }),
    )["id"]
        .clone()
    };
    fail_vault_writes(&session_dir(&demo).join(dw_vault::VAULT_DIR), &UNCLEAR_NEW);
    let encrypt = |new: &str| json!({ "newPassphrase": new, "grantId": grant() });
    demo.err(
        "encrypt_vault",
        encrypt("new words"),
        "vault.change_unclear",
    );
    demo.err(
        "encrypt_vault",
        encrypt("other words"),
        "app.device_unlock_restart",
    );
    demo.ok("close_network", json!({}));
    demo.open();
    demo.ok("unlock", json!({ "passphrase": "new words" }));
}

/// The first passphrase: undone, the wallet asks for none after a restart. Unclear, it may ask for the new one.
#[test]
fn an_encryption_that_fails_leaves_a_way_in_after_a_restart() {
    for (faults, code, encrypted) in [
        (&UNDONE[..], "storage", false),
        (&UNCLEAR_OLD[..], "vault.change_unclear", false),
        (&UNCLEAR_NEW[..], "vault.change_unclear", true),
    ] {
        let demo = Demo::new();
        demo.open();
        demo.ok("create_vault", json!({ "passphrase": null }));
        let grant = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": { "kind": "unencrypted" } }),
        )["id"]
            .clone();
        fail_vault_writes(&session_dir(&demo).join(dw_vault::VAULT_DIR), faults);
        demo.err(
            "encrypt_vault",
            json!({ "newPassphrase": "new words", "grantId": grant }),
            code,
        );
        demo.ok("close_network", json!({}));
        demo.open();
        assert_eq!(
            demo.ok("lock_status", json!({}))["encrypted"],
            encrypted,
            "{faults:?}"
        );
        if encrypted {
            let status = demo.ok("unlock", json!({ "passphrase": "new words" }));
            assert_eq!(status["state"], "unlocked");
        }
    }
}

#[test]
fn pin_to_passphrase_and_back() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.err(
        "pin_to_passphrase",
        json!({ "pin": OTHER, "newPassphrase": "correct horse battery" }),
        "app.pin_wrong",
    );
    demo.ok(
        "pin_to_passphrase",
        json!({ "pin": PIN, "newPassphrase": "correct horse battery" }),
    );
    crate::device_unlock_tests::wait_for_a_backup(&demo);
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (status["pin"].clone(), status["protected"].clone()),
        (json!(false), json!(false)),
        "{status}"
    );
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_pin",
        json!({ "pin": PIN, "mixingOnly": false }),
        "app.pin_not_protected",
    );
    demo.ok("unlock", json!({ "passphrase": "correct horse battery" }));
    demo.err(
        "passphrase_to_pin",
        json!({ "passphrase": "wrong", "newPin": "222222" }),
        "vault.wrong_passphrase",
    );
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pin"],
        false,
        "a refused change leaves no PIN"
    );
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": "correct horse battery", "newPin": "222222" }),
    );
    demo.ok("lock", json!({}));
    demo.err(
        "unlock",
        json!({ "passphrase": "correct horse battery" }),
        "app.pin_required",
    );
    assert_eq!(unlock_pin(&demo, "222222").unwrap()["state"], "unlocked");
}

/// Whether the backup `file` restores with `passphrase` on another device.
fn restores_with(file: &std::path::Path, passphrase: &str) -> bool {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": null }));
    // The app takes a file from its own backups folder once it has listed it.
    let folder = demo.ok("backup_directory", json!({}));
    let folder = std::path::Path::new(folder.as_str().unwrap());
    std::fs::create_dir_all(folder).unwrap();
    let copy = folder.join(file.file_name().unwrap());
    std::fs::copy(file, &copy).unwrap();
    let listed = demo.ok("automatic_backups", json!({ "walletId": null }));
    assert_eq!(listed[0]["path"].as_str(), copy.to_str(), "{listed}");
    match demo.call(
        "restore_backup",
        json!({ "path": copy, "passphrase": passphrase }),
    ) {
        Ok(_) => true,
        Err(e) => {
            assert_eq!(e["code"], "backup.wrong_passphrase", "{e}");
            false
        }
    }
}

/// An automatic backup from before the wallet moved to a PIN, whatever its
/// length and however often it changes, opens with the passphrase the user
/// knew. Once the wallet takes a passphrase again it opens with that one
/// alone. A reset to a PIN keeps the vault it replaced and its backup, and
/// so does the next move to a passphrase. Under a PIN no backup is made.
#[test]
fn earlier_backups_follow_a_passphrase_and_never_a_pin() {
    const FIRST: &str = "correct horse battery";
    const NEXT: &str = "another horse battery";
    const LAST: &str = "a third horse battery";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": FIRST }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet = created["walletId"].as_str().unwrap().to_owned();
    let listed = || -> Vec<std::path::PathBuf> {
        let listed = demo.ok("automatic_backups", json!({ "walletId": wallet }));
        (listed.as_array().unwrap().iter())
            .map(|b| b["path"].as_str().unwrap().into())
            .collect()
    };
    // The one backup there is, given an earlier day's name.
    let set_aside = |day: u32| {
        eventually(|| {
            listed()
                .iter()
                .any(|p| !p.to_string_lossy().contains(".2020-"))
        });
        let new = (listed().into_iter())
            .find(|p| !p.to_string_lossy().contains(".2020-"))
            .unwrap();
        let old = new.with_file_name(format!("{wallet}.2020-01-{day:02}-00-00.dwbackup"));
        std::fs::rename(&new, &old).unwrap();
        let bytes = std::fs::read(&old).unwrap();
        (old, bytes)
    };
    let (old, bytes) = set_aside(1);
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": FIRST, "newPin": SHORT }),
    );
    demo.ok("change_pin", json!({ "oldPin": SHORT, "newPin": PIN }));
    // Time for a backup that should not be made.
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(listed(), std::slice::from_ref(&old));
    assert!(restores_with(&old, FIRST));
    assert_eq!(std::fs::read(&old).unwrap(), bytes);

    demo.ok(
        "pin_to_passphrase",
        json!({ "pin": PIN, "newPassphrase": NEXT }),
    );
    eventually(|| std::fs::read(&old).unwrap() != bytes);
    assert!(restores_with(&old, NEXT));
    assert!(!restores_with(&old, FIRST));

    let (kept, kept_bytes) = set_aside(2);
    let copies = || demo.ok("lock_status", json!({}))["replacedVaultCopies"].clone();
    assert_eq!(copies(), Value::Null);
    demo.ok(
        "recover_with_pin",
        json!({ "walletId": wallet, "mnemonic": created["mnemonic"], "bip39Passphrase": "", "pin": SHORT }),
    );
    // Time for a run or a backup that should not happen.
    std::thread::sleep(Duration::from_secs(2));
    // The move above backs up twice, so a second file may be there.
    if listed()
        .iter()
        .any(|p| !p.to_string_lossy().contains(".2020-"))
    {
        let (again, _) = set_aside(3);
        assert!(restores_with(&again, NEXT), "not one made under the PIN");
    }
    assert!(restores_with(&kept, NEXT));
    assert_eq!(std::fs::read(&kept).unwrap(), kept_bytes);
    assert_eq!(copies(), json!(1));
    demo.ok(
        "pin_to_passphrase",
        json!({ "pin": SHORT, "newPassphrase": LAST }),
    );
    let of_before = |p: &std::path::PathBuf| p.to_string_lossy().contains(".2020-");
    eventually(|| listed().iter().any(|p| !of_before(p)));
    for file in listed().iter().filter(|p| !of_before(p)) {
        assert!(restores_with(file, LAST), "{file:?}");
    }
    assert!(restores_with(&old, NEXT));
    assert_eq!(std::fs::read(&kept).unwrap(), kept_bytes);
    assert_eq!(copies(), json!(1));
}

/// Guessing the passphrase of a backup from before the PIN never counts as a
/// wrong unlock: it waits after three, and the PIN still opens the vault at once.
#[test]
fn guessing_an_earlier_backups_passphrase_does_not_lock_the_pin_out() {
    const FIRST: &str = "correct horse battery";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": FIRST }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    crate::device_unlock_tests::wait_for_a_backup(&demo);
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": FIRST, "newPin": PIN }),
    );
    let listed = demo.ok("backups", json!({}));
    let restore = |p: &str| json!({ "path": listed[0]["path"], "passphrase": p });
    demo.err("restore_backup", restore(FIRST), "backup.already_exists");
    for guess in ["one", "two", "three"] {
        demo.err("restore_backup", restore(guess), "backup.wrong_passphrase");
    }
    demo.err("restore_backup", restore("four"), "vault.throttled");
    demo.ok("lock", json!({}));
    demo.ok(
        "unlock_with_pin",
        json!({ "pin": PIN, "mixingOnly": false }),
    );
}

/// A PIN wallet whose vault file an earlier version wrote, so that it does
/// not say what kind of passphrase it has: its slot does. The backup from
/// before the PIN keeps every byte and opens with the passphrase from then.
#[test]
fn a_pin_wallet_from_an_earlier_version_keeps_the_backups_from_before_its_pin() {
    const FIRST: &str = "correct horse battery";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": FIRST }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    crate::device_unlock_tests::wait_for_a_backup(&demo);
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": FIRST, "newPin": PIN }),
    );
    let listed = demo.ok("automatic_backups", json!({ "walletId": null }));
    let old: std::path::PathBuf = listed[0]["path"].as_str().unwrap().into();
    let bytes = std::fs::read(&old).unwrap();
    let vault = {
        let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
        session.vault().dir().join("vault.dwv")
    };
    demo.ok("close_network", json!({}));
    let mut file: Value = serde_json::from_slice(&std::fs::read(&vault).unwrap()).unwrap();
    let slot = file["slot_p"].as_object_mut().unwrap();
    assert_eq!(slot.remove("copies_follow"), Some(json!(false)));
    std::fs::write(&vault, serde_json::to_vec(&file).unwrap()).unwrap();
    demo.open();
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    // Time for a run that should not happen.
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(std::fs::read(&old).unwrap(), bytes);
    assert!(restores_with(&old, FIRST));
}

/// A reset to a passphrase on a phone that had a PIN: the backup from before
/// the PIN stays as it is, and so does the replaced vault, beside the new
/// vault's own backup.
#[test]
fn a_reset_to_a_passphrase_from_a_pin_keeps_the_earlier_backups() {
    const FIRST: &str = "correct horse battery";
    const LAST: &str = "another horse battery";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": FIRST }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let wallet = created["walletId"].as_str().unwrap().to_owned();
    let listed = || -> Vec<std::path::PathBuf> {
        let listed = demo.ok("automatic_backups", json!({ "walletId": null }));
        (listed.as_array().unwrap().iter())
            .map(|b| b["path"].as_str().unwrap().into())
            .collect()
    };
    crate::device_unlock_tests::wait_for_a_backup(&demo);
    let new = listed().remove(0);
    let old = new.with_file_name(format!("{wallet}.2020-01-01-00-00.dwbackup"));
    std::fs::rename(&new, &old).unwrap();
    let bytes = std::fs::read(&old).unwrap();
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": FIRST, "newPin": PIN }),
    );
    demo.ok(
        "recover_with_mnemonic",
        json!({ "walletId": wallet, "mnemonic": created["mnemonic"], "bip39Passphrase": "", "newPassphrase": LAST }),
    );
    eventually(|| listed().len() == 2);
    for file in listed().iter().filter(|p| **p != old) {
        assert!(restores_with(file, LAST), "{file:?}");
        assert!(!restores_with(file, FIRST), "{file:?}");
    }
    assert_eq!(std::fs::read(&old).unwrap(), bytes);
    assert!(restores_with(&old, FIRST));
    assert_eq!(
        demo.ok("lock_status", json!({}))["replacedVaultCopies"],
        json!(1)
    );
}

#[test]
fn a_device_protected_wallet_takes_a_pin_without_a_new_vault() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let vault_before = demo.ok("lock_status", json!({}));
    let status = demo.ok(
        "device_to_pin",
        json!({ "newPin": PIN, "prompt": prompt() }),
    );
    assert_eq!(status["pin"], true, "{status}");
    demo.ok("lock", json!({}));
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_required",
    );
    assert_eq!(
        demo.ok("lock_status", json!({}))["walletsWithSecrets"],
        vault_before["walletsWithSecrets"]
    );
}

/// "Set a PIN" on a device-protected wallet, stopped by a crash at each of its writes. Before
/// the seal is written the wallet is still device-protected (its device slot opens it), never a
/// PIN wallet whose PIN is gone; with the seal written the PIN opens it, and a new "Set a PIN"
/// after a stop works.
#[test]
fn set_a_pin_on_a_device_wallet_cut_short_keeps_device_unlock() {
    // 1: before the attempt record (the index alone); 2: before the seal.
    for stop_at in [1, 2] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
        demo.ok("create_wallet", json!({ "wordCount": 12 }));
        *store.stop_at_bound_write.lock().unwrap() = Some(stop_at);
        demo.call(
            "device_to_pin",
            json!({ "newPin": PIN, "prompt": prompt() }),
        )
        .expect_err("the process ended");
        assert!(
            session_dir(&demo).join("pin-unlock.json").exists(),
            "stop {stop_at}"
        );
        demo.ok("lock", json!({}));
        let status = demo.ok("device_unlock_status", json!({}));
        assert_eq!(
            (&status["pin"], &status["protected"], &status["keyLost"]),
            (&json!(false), &json!(true), &json!(false)),
            "stop {stop_at}: {status}"
        );
        assert_eq!(
            demo.ok(
                "unlock_with_device",
                json!({ "mixingOnly": false, "prompt": prompt() })
            )["state"],
            "unlocked",
            "stop {stop_at}"
        );
        let status = demo.ok(
            "device_to_pin",
            json!({ "newPin": PIN, "prompt": prompt() }),
        );
        assert_eq!(status["pin"], true, "stop {stop_at}: {status}");
        demo.ok("lock", json!({}));
        assert_eq!(
            unlock_pin(&demo, PIN).unwrap()["state"],
            "unlocked",
            "stop {stop_at}"
        );
    }
}

/// "Set a PIN" on a device-protected wallet stopped at its last point: the seal written, the
/// process ended before `commit` (the index still pending and marked, the device slot still
/// there). The PIN opens the wallet, that unlock clears the mark and removes the device slot, and
/// nothing reads as lost.
#[test]
fn set_a_pin_on_a_device_wallet_stopped_before_its_commit_opens_with_the_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let state = demo.handle().state::<AppState>();
    let dir = session_dir(&demo);
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    // What `device_to_pin` does up to its commit.
    let slot = tauri::async_runtime::block_on(state.device.slot(
        &dir,
        crate::device_unlock::SlotKind::Device,
        session.vault().vault_id(),
    ))
    .unwrap()
    .expect("a device slot");
    let secret = tauri::async_runtime::block_on(
        state
            .device
            .read(&slot, serde_json::from_value(prompt()).unwrap()),
    )
    .unwrap();
    tauri::async_runtime::block_on(state.device.create_pin(
        &dir,
        None,
        None,
        &secret,
        PIN,
        PinMark::FromDevice,
    ))
    .unwrap();
    drop((secret, session));
    demo.ok("lock", json!({}));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(false)),
        "{status}"
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    assert!(!dir.join("device-unlock.json").exists());
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir.join("pin-unlock.json")).unwrap()).unwrap();
    assert_eq!(index.get("superseding"), None, "{index}");
    demo.ok("lock", json!({}));
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// A device-lock wallet whose "Set a PIN" sealed its PIN and then failed to commit it: a directory
/// in the way of the index's next write (`pin-unlock.json.tmp`), made right after the seal. The
/// wallet, its dir and the blocker (still in place), its id and phrase.
fn set_a_pin_whose_commit_failed(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
) -> (Demo, std::path::PathBuf, std::path::PathBuf, String, String) {
    let demo = phone(store, clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let dir = session_dir(&demo);
    let blocker = dir.join("pin-unlock.json.tmp");
    let made = blocker.clone();
    // The record, then the seal: the index's next write fails after both.
    *store.after_bound_write.lock().unwrap() =
        Some((2, Box::new(move || std::fs::create_dir(&made).unwrap())));
    let status = demo.ok(
        "device_to_pin",
        json!({ "newPin": PIN, "prompt": prompt() }),
    );
    assert_eq!(status["pin"], true, "{status}");
    assert!(blocker.is_dir());
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir.join("pin-unlock.json")).unwrap()).unwrap();
    assert_eq!(
        (&index["superseding"], &index["fromDevice"]),
        (&json!(true), &json!(true)),
        "{index}"
    );
    (
        demo,
        dir,
        blocker,
        created["walletId"].as_str().unwrap().to_owned(),
        created["mnemonic"].as_str().unwrap().to_owned(),
    )
}

/// A commit that fails keeps the device slot; a PIN unlock whose clear of the mark fails keeps it
/// too; the PIN unlock that clears the mark removes it.
#[test]
fn the_device_slot_goes_only_once_the_pin_slot_is_unmarked() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    assert!(dir.join("device-unlock.json").exists());
    demo.ok("lock", json!({}));
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    assert!(dir.join("device-unlock.json").exists());
    std::fs::remove_dir(&blocker).unwrap();
    demo.ok("lock", json!({}));
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    assert!(!dir.join("device-unlock.json").exists());
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir.join("pin-unlock.json")).unwrap()).unwrap();
    assert_eq!(
        (index.get("superseding"), index.get("fromDevice")),
        (None, None),
        "{index}"
    );
}

/// Ten wrong PINs on a backed-up wallet whose "Set a PIN" never committed: a destroyed PIN wallet
/// (restore with the phrase), never the device lock the PIN replaced.
#[test]
fn a_set_a_pin_never_committed_and_then_destroyed_reads_as_a_destroyed_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, wallet, mnemonic) = set_a_pin_whose_commit_failed(&store, &clock);
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    back_up(&demo, &wallet, &mnemonic);
    std::fs::remove_dir(&blocker).unwrap();
    demo.ok("lock", json!({}));
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong",
            "attempt {n}"
        );
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(true)),
        "{status}"
    );
    assert!(!dir.join("device-unlock.json").exists());
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_required",
    );
}

/// The PIN's biometric item opening the vault clears the mark and removes the device slot, as the
/// PIN does.
#[test]
fn a_pin_biometric_unlock_ends_an_unfinished_set_a_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    let status = demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    assert_eq!(status["biometricUnlock"], true, "{status}");
    assert!(dir.join("device-unlock.json").exists());
    demo.ok("lock", json!({}));
    assert_eq!(
        demo.ok(
            "unlock_with_biometrics",
            json!({ "mixingOnly": false, "prompt": prompt() })
        )["state"],
        "unlocked"
    );
    assert!(!dir.join("device-unlock.json").exists());
    let index: Value =
        serde_json::from_slice(&std::fs::read(dir.join("pin-unlock.json")).unwrap()).unwrap();
    assert_eq!(index.get("superseding"), None, "{index}");
}

fn pin_index(dir: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("pin-unlock.json")).unwrap()).unwrap()
}

/// "Use a passphrase" stopped after the vault took `new` and before its slots went: the PIN slot
/// marked, the vault on `new`, every other slot left as it was.
fn use_a_passphrase_stopped_after_the_change(demo: &Demo, dir: &std::path::Path, new: &str) {
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let pin =
        tauri::async_runtime::block_on(state.device.pin_slot(dir, session.vault().vault_id()))
            .unwrap()
            .expect("a PIN slot");
    let secret = tauri::async_runtime::block_on(state.device.pin_attempt(
        &tauri::async_runtime::block_on(state.device.pin_turn()),
        &pin,
        Zeroizing::new(PIN.to_owned()),
        Cap::Waits,
    ))
    .unwrap();
    tauri::async_runtime::block_on(state.device.mark_superseding(
        dir,
        crate::device_unlock::SlotKind::Pin,
        &pin,
        true,
    ))
    .unwrap();
    tauri::async_runtime::block_on(
        session.change_passphrase(secret.passphrase(), Zeroizing::new(new.as_bytes().to_vec())),
    )
    .unwrap();
}

/// "Use a passphrase" after a "Set a PIN" whose commit failed: the device slot goes before the
/// PIN slot is marked, and a change refused without a write clears the mark (the PIN's secret
/// still opens the vault), leaving no device lock; ten wrong PINs then read as an unmarked,
/// destroyed PIN wallet.
#[test]
fn use_a_passphrase_forgets_a_set_a_pin_device_slot_before_it_marks() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, wallet, mnemonic) = set_a_pin_whose_commit_failed(&store, &clock);
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    back_up(&demo, &wallet, &mnemonic);
    std::fs::remove_dir(&blocker).unwrap();
    demo.call(
        "pin_to_passphrase",
        json!({ "pin": PIN, "newPassphrase": "" }),
    )
    .expect_err("an empty passphrase is refused");
    assert!(!dir.join("device-unlock.json").exists());
    let index = pin_index(&dir);
    assert_eq!(
        (index.get("superseding"), index.get("fromDevice")),
        (None, None),
        "{index}"
    );
    demo.ok("lock", json!({}));
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong",
            "attempt {n}"
        );
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(true)),
        "{status}"
    );
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_required",
    );
}

/// Marking a "Set a PIN" slot for a passphrase change writes a plain mark: its device origin goes.
#[test]
fn marking_a_set_a_pin_slot_makes_its_mark_plain() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let pin =
        tauri::async_runtime::block_on(state.device.pin_slot(&dir, session.vault().vault_id()))
            .unwrap()
            .unwrap();
    let mark = |on: bool| {
        tauri::async_runtime::block_on(state.device.mark_superseding(
            &dir,
            crate::device_unlock::SlotKind::Pin,
            &pin,
            on,
        ))
        .unwrap()
    };
    assert!(mark(true));
    let index = pin_index(&dir);
    assert_eq!(
        (index.get("superseding"), index.get("fromDevice")),
        (Some(&json!(true)), None),
        "{index}"
    );
    assert!(mark(false));
    let index = pin_index(&dir);
    assert_eq!(
        (index.get("superseding"), index.get("fromDevice")),
        (None, None),
        "{index}"
    );
}

/// The reviewers' chain: "Set a PIN" whose commit failed, then "Use a passphrase" stopped after
/// the vault took the new passphrase with the device slot still there. The PIN the vault refuses
/// takes the device slot with it, and the new passphrase unlocks.
#[test]
fn a_typed_passphrase_unlocks_after_use_a_passphrase_stopped_over_a_device_slot() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    use_a_passphrase_stopped_after_the_change(&demo, &dir, "new words");
    assert!(dir.join("device-unlock.json").exists());
    demo.ok("lock", json!({}));
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.device_unlock_not_protected"
    );
    assert!(!dir.join("device-unlock.json").exists());
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// The same chain, met first with the PIN's biometric item: its refusal says what the PIN's
/// would, and the new passphrase unlocks.
#[test]
fn a_pin_biometric_refused_after_use_a_passphrase_stopped_lets_the_passphrase_in() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    use_a_passphrase_stopped_after_the_change(&demo, &dir, "new words");
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    assert!(!dir.join("device-unlock.json").exists());
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// A device-lock wallet whose vault no longer takes the device secret, unmarked: the slot is set
/// aside (its entry kept) and the passphrase the vault takes unlocks.
#[test]
fn a_device_slot_the_vault_refuses_gives_way_to_the_passphrase_and_is_kept_aside() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, label) = a_device_slot_the_vault_refuses(&store, &clock);
    demo.err(
        "unlock",
        json!({ "passphrase": "new words" }),
        "app.device_unlock_required",
    );
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    assert!(!dir.join("device-unlock.json").exists());
    assert_eq!(
        set_aside(&dir),
        [format!("device-unlock.refused.{label}.json")]
    );
    assert!(store.entries.lock().unwrap().contains_key(&label));
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["protected"],
        false
    );
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// The attempt that may destroy the seal of a "Set a PIN" slot still marked from the device lock
/// is tried only once the mark is gone: a mark that can't be cleared tries nothing.
#[test]
fn the_last_pin_attempt_on_a_set_a_pin_slot_waits_for_its_mark_to_go() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, wallet, mnemonic) = set_a_pin_whose_commit_failed(&store, &clock);
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    back_up(&demo, &wallet, &mnemonic);
    std::fs::remove_dir(&blocker).unwrap();
    demo.ok("lock", json!({}));
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong",
            "attempt {n}"
        );
    }
    std::fs::create_dir(&blocker).unwrap();
    clock.advance_secs(10 * 86_400 * 40);
    let e = unlock_pin(&demo, OTHER).unwrap_err();
    assert!(
        !["app.pin_wrong", "app.pin_destroyed"].contains(&code(&e)),
        "{e}"
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(false)),
        "{status}"
    );
    std::fs::remove_dir(&blocker).unwrap();
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(true)),
        "{status}"
    );
    assert!(!dir.join("device-unlock.json").exists());
}

/// "Use a passphrase" right after a "Set a PIN" whose commit failed, on a backed-up wallet,
/// stopped once the vault took `new` and before the PIN slot went; then nine wrong PINs.
fn use_a_passphrase_after_a_failed_set_a_pin_stopped(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
    new: &str,
) -> (Demo, std::path::PathBuf) {
    let (demo, dir, blocker, wallet, mnemonic) = set_a_pin_whose_commit_failed(store, clock);
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    back_up(&demo, &wallet, &mnemonic);
    std::fs::remove_dir(&blocker).unwrap();
    let state = demo.handle().state::<AppState>();
    *state.device.forget_fails.lock().unwrap() = Some(crate::device_unlock::SlotKind::Pin);
    demo.ok(
        "pin_to_passphrase",
        json!({ "pin": PIN, "newPassphrase": new }),
    );
    *state.device.forget_fails.lock().unwrap() = None;
    assert!(!dir.join("device-unlock.json").exists());
    assert_eq!(pin_index(&dir)["superseding"], true);
    demo.ok("lock", json!({}));
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong",
            "attempt {n}"
        );
    }
    clock.advance_secs(10 * 86_400 * 40);
    (demo, dir)
}

/// "Use a passphrase" that could not forget a "Set a PIN"'s device slot changes nothing: the mark
/// keeps its device origin, so ten wrong PINs still read as a destroyed PIN wallet, never the
/// device lock.
#[test]
fn use_a_passphrase_that_kept_the_device_slot_keeps_the_set_a_pin_mark() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, wallet, mnemonic) = set_a_pin_whose_commit_failed(&store, &clock);
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    back_up(&demo, &wallet, &mnemonic);
    std::fs::remove_dir(&blocker).unwrap();
    let state = demo.handle().state::<AppState>();
    *state.device.forget_fails.lock().unwrap() = Some(crate::device_unlock::SlotKind::Device);
    demo.call(
        "pin_to_passphrase",
        json!({ "pin": PIN, "newPassphrase": "new words" }),
    )
    .expect_err("the device slot stayed");
    *state.device.forget_fails.lock().unwrap() = None;
    let index = pin_index(&dir);
    assert_eq!(
        (&index["superseding"], &index["fromDevice"]),
        (&json!(true), &json!(true)),
        "{index}"
    );
    demo.ok("lock", json!({}));
    for _ in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        unlock_pin(&demo, OTHER).unwrap_err();
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_required",
    );
}

/// "Use a passphrase" over a "Set a PIN" whose secret the vault already refuses (an earlier one
/// stopped after the change): nothing is written, the marked slots go, and the passphrase the
/// vault takes unlocks.
#[test]
fn use_a_passphrase_over_a_set_a_pin_the_vault_refuses_lets_the_passphrase_in() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let pin =
        tauri::async_runtime::block_on(state.device.pin_slot(&dir, session.vault().vault_id()))
            .unwrap()
            .unwrap();
    let secret = tauri::async_runtime::block_on(state.device.pin_attempt(
        &tauri::async_runtime::block_on(state.device.pin_turn()),
        &pin,
        Zeroizing::new(PIN.to_owned()),
        Cap::Waits,
    ))
    .unwrap();
    tauri::async_runtime::block_on(
        session.change_passphrase(secret.passphrase(), Zeroizing::new(b"new words".to_vec())),
    )
    .unwrap();
    drop((secret, session));
    assert_eq!(
        code(
            &demo
                .call(
                    "pin_to_passphrase",
                    json!({ "pin": PIN, "newPassphrase": "other words" }),
                )
                .unwrap_err()
        ),
        "app.device_unlock_not_protected"
    );
    assert!(!dir.join("pin-unlock.json").exists());
    assert!(!dir.join("device-unlock.json").exists());
    demo.ok("lock", json!({}));
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// The chain above, and a wrong tenth PIN: the new passphrase still unlocks.
#[test]
fn a_wrong_last_pin_after_use_a_passphrase_stopped_lets_the_new_passphrase_in() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _) = use_a_passphrase_after_a_failed_set_a_pin_stopped(&store, &clock, "new words");
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// The chain above, and a right tenth PIN: its secret is refused, the PIN slot goes, and the new
/// passphrase unlocks.
#[test]
fn a_right_last_pin_after_use_a_passphrase_stopped_lets_the_new_passphrase_in() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir) =
        use_a_passphrase_after_a_failed_set_a_pin_stopped(&store, &clock, "new words");
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.device_unlock_not_protected"
    );
    assert!(!dir.join("pin-unlock.json").exists());
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// A device-lock wallet's vault after its passphrase changed behind the device slot's back: the
/// slot the vault now refuses. The wallet, its dir and the slot's label.
fn a_device_slot_the_vault_refuses(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
) -> (Demo, std::path::PathBuf, String) {
    let demo = phone(store, clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    let dir = session_dir(&demo);
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let slot = tauri::async_runtime::block_on(state.device.slot(
        &dir,
        crate::device_unlock::SlotKind::Device,
        session.vault().vault_id(),
    ))
    .unwrap()
    .unwrap();
    let secret = tauri::async_runtime::block_on(
        state
            .device
            .read(&slot, serde_json::from_value(prompt()).unwrap()),
    )
    .unwrap();
    tauri::async_runtime::block_on(
        session.change_passphrase(secret.passphrase(), Zeroizing::new(b"new words".to_vec())),
    )
    .unwrap();
    drop((secret, session));
    demo.ok("lock", json!({}));
    (demo, dir, slot.label)
}

fn set_aside(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("device-unlock.refused."))
        .collect();
    names.sort();
    names
}

/// A second device slot set aside keeps the first: both stay deletable, and Wipe deletes both
/// entries and both files.
#[test]
fn wipe_deletes_every_device_slot_set_aside() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, first) = a_device_slot_the_vault_refuses(&store, &clock);
    demo.behind_lock_gate();
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    demo.ok("unlock", json!({ "passphrase": "new words" }));
    // Another device slot the vault refuses, as one a failed clean-up left.
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let vault_id = session.vault().vault_id().unwrap();
    let second = tauri::async_runtime::block_on(state.device.create(
        &dir,
        crate::device_unlock::SlotKind::Device,
        None,
        None,
        &DeviceSecret::generate().unwrap(),
        serde_json::from_value(prompt()).unwrap(),
    ))
    .unwrap();
    assert!(tauri::async_runtime::block_on(state.device.commit(
        &dir,
        crate::device_unlock::SlotKind::Device,
        second.clone(),
        vault_id,
    )));
    drop(session);
    demo.ok("lock", json!({}));
    demo.err(
        "unlock_with_device",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    let mut both = [&first, &second].map(|l| format!("device-unlock.refused.{l}.json"));
    both.sort();
    assert_eq!(set_aside(&dir), both);
    assert!(
        [&first, &second]
            .iter()
            .all(|l| store.entries.lock().unwrap().contains_key(*l))
    );
    demo.ok(
        "destroy_vault",
        json!({ "credential": { "kind": "passphrase", "passphrase": "new words" } }),
    );
    assert_eq!(set_aside(&dir), Vec::<String>::new());
    assert!(
        store
            .entries
            .lock()
            .unwrap()
            .keys()
            .all(|l| !l.starts_with("dw-unlock-")),
        "{:?}",
        store.entries.lock().unwrap().keys().collect::<Vec<_>>()
    );
}

/// A device slot set aside under `file` in `dir`, with its entry: its index names `label` for the
/// vault `vault_id`, or the file holds `{not json` when `vault_id` is `None`.
fn put_set_aside(
    store: &FakeStore,
    dir: &std::path::Path,
    file: &str,
    label: &str,
    vault_id: Option<&str>,
) {
    let body = match vault_id {
        Some(id) => json!({ "version": 1, "slot": label, "vaultId": id }).to_string(),
        None => "{not json".to_owned(),
    };
    std::fs::write(dir.join(file), body).unwrap();
    store
        .entries
        .lock()
        .unwrap()
        .insert(label.to_owned(), Zeroizing::new(vec![9; 32]));
}

fn unlock_label(n: u8) -> String {
    format!("dw-unlock-{}", hex::encode([n; 16]))
}

/// A wallet an earlier candidate left after a failed "Set a PIN" and "Use a passphrase": its PIN
/// slot still marked from the device lock, the device slot gone, the vault on the new passphrase.
/// While attempts are left, the right PIN once lets the passphrase in (the release notes say so).
#[test]
fn an_earlier_candidates_wallet_takes_its_passphrase_after_one_right_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, ..) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let pin =
        tauri::async_runtime::block_on(state.device.pin_slot(&dir, session.vault().vault_id()))
            .unwrap()
            .unwrap();
    let secret = tauri::async_runtime::block_on(state.device.pin_attempt(
        &tauri::async_runtime::block_on(state.device.pin_turn()),
        &pin,
        Zeroizing::new(PIN.to_owned()),
        Cap::Waits,
    ))
    .unwrap();
    tauri::async_runtime::block_on(
        session.change_passphrase(secret.passphrase(), Zeroizing::new(b"new words".to_vec())),
    )
    .unwrap();
    tauri::async_runtime::block_on(
        state
            .device
            .forget(&dir, crate::device_unlock::SlotKind::Device),
    )
    .unwrap();
    drop((secret, session));
    assert_eq!(
        (
            &pin_index(&dir)["superseding"],
            &pin_index(&dir)["fromDevice"]
        ),
        (&json!(true), &json!(true))
    );
    demo.ok("lock", json!({}));
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.device_unlock_not_protected"
    );
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// Every recovery keeps no device slot set aside for the vault it replaces, whatever protects
/// the new one.
#[test]
fn a_recovery_keeps_no_device_slot_set_aside() {
    let label = unlock_label(0xab);
    for (command, extra) in [
        (
            "recover_with_mnemonic",
            json!({ "newPassphrase": "new words" }),
        ),
        ("recover_with_device", json!({ "prompt": prompt() })),
        ("recover_with_pin", json!({ "pin": PIN })),
    ] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        demo.ok("create_vault", json!({ "passphrase": "words" }));
        let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
        let dir = session_dir(&demo);
        put_set_aside(
            &store,
            &dir,
            "device-unlock.refused.json",
            &label,
            Some(&"00".repeat(32)),
        );
        let mut args = json!({
            "walletId": created["walletId"],
            "mnemonic": created["mnemonic"],
            "bip39Passphrase": "",
        });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        demo.ok(command, args);
        assert_eq!(set_aside(&dir), Vec::<String>::new(), "{command}");
        assert!(
            !store.entries.lock().unwrap().contains_key(&label),
            "{command}"
        );
    }
}

/// A set-aside entry the store refuses to delete: Wipe still goes through, and the entry stays
/// named in its file until the next new vault deletes it.
#[test]
fn a_set_aside_entry_the_store_refuses_stays_named_for_the_next_vault() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": "words" }));
    let dir = session_dir(&demo);
    let label = unlock_label(1);
    put_set_aside(
        &store,
        &dir,
        "device-unlock.refused.json",
        &label,
        Some(&"00".repeat(32)),
    );
    store.refuse_delete.lock().unwrap().push(label.clone());
    let status = demo.ok(
        "destroy_vault",
        json!({ "credential": { "kind": "passphrase", "passphrase": "words" } }),
    );
    assert_eq!(status["state"], "noVault", "{status}");
    assert_eq!(set_aside(&dir), ["device-unlock.refused.json"]);
    assert!(store.entries.lock().unwrap().contains_key(&label));
    store.refuse_delete.lock().unwrap().clear();
    demo.ok("create_vault", json!({ "passphrase": "words" }));
    assert_eq!(set_aside(&dir), Vec::<String>::new());
    assert!(!store.entries.lock().unwrap().contains_key(&label));
}

/// A start on a vault deletes the device slots set aside for another vault (what an earlier
/// wipe, new vault or recovery could not delete) and keeps the one set aside for this vault.
#[test]
fn a_start_deletes_the_device_slots_set_aside_for_another_vault() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": "words" }));
    let dir = session_dir(&demo);
    let state = demo.handle().state::<AppState>();
    let ours = hex::encode(
        tauri::async_runtime::block_on(state.session())
            .unwrap()
            .vault()
            .vault_id()
            .unwrap(),
    );
    let (other, kept) = (unlock_label(2), unlock_label(3));
    put_set_aside(
        &store,
        &dir,
        &format!("device-unlock.refused.{other}.json"),
        &other,
        Some(&"00".repeat(32)),
    );
    put_set_aside(
        &store,
        &dir,
        &format!("device-unlock.refused.{kept}.json"),
        &kept,
        Some(&ours),
    );
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(
        set_aside(&dir),
        [format!("device-unlock.refused.{kept}.json")]
    );
    let entries = store.entries.lock().unwrap();
    assert!(!entries.contains_key(&other) && entries.contains_key(&kept));
}

/// A set-aside file that can't be read goes only with its entry: one named after its label has
/// that entry deleted, then goes; one that names no label (an earlier build's) stays.
#[test]
fn an_unreadable_set_aside_file_goes_only_with_its_entry() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let dir = session_dir(&demo);
    let (named, refused) = (unlock_label(4), unlock_label(5));
    put_set_aside(
        &store,
        &dir,
        &format!("device-unlock.refused.{named}.json"),
        &named,
        None,
    );
    put_set_aside(
        &store,
        &dir,
        &format!("device-unlock.refused.{refused}.json"),
        &refused,
        None,
    );
    std::fs::write(dir.join("device-unlock.refused.json"), "{not json").unwrap();
    store.refuse_delete.lock().unwrap().push(refused.clone());
    demo.ok("create_vault", json!({ "passphrase": "words" }));
    assert_eq!(
        set_aside(&dir),
        [
            format!("device-unlock.refused.{refused}.json"),
            "device-unlock.refused.json".to_owned()
        ]
    );
    let entries = store.entries.lock().unwrap();
    assert!(!entries.contains_key(&named) && entries.contains_key(&refused));
}

/// A set-aside file that can't be removed does not stop the others: every one after it goes too.
#[test]
fn a_set_aside_file_that_cannot_go_leaves_the_rest_going() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let dir = session_dir(&demo);
    let stuck = unlock_label(0x80);
    std::fs::create_dir(dir.join(format!("device-unlock.refused.{stuck}.json"))).unwrap();
    let labels: Vec<String> = (0..30u8).map(|n| unlock_label(0x10 + n)).collect();
    for label in &labels {
        put_set_aside(
            &store,
            &dir,
            &format!("device-unlock.refused.{label}.json"),
            label,
            Some(&"00".repeat(32)),
        );
    }
    demo.ok("create_vault", json!({ "passphrase": "words" }));
    assert_eq!(
        set_aside(&dir),
        [format!("device-unlock.refused.{stuck}.json")]
    );
    let entries = store.entries.lock().unwrap();
    assert!(labels.iter().all(|l| !entries.contains_key(l)));
}

/// A new vault keeps no device slot set aside for an earlier one, whatever protects it; a file an
/// earlier build named `device-unlock.refused.json` goes too.
#[test]
fn a_new_vault_keeps_no_device_slot_set_aside() {
    let label = format!("dw-unlock-{}", "ab".repeat(16));
    for (command, args) in [
        ("create_vault", json!({ "passphrase": "words" })),
        ("create_vault_with_device", json!({ "prompt": prompt() })),
        ("create_vault_with_pin", json!({ "pin": PIN })),
    ] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        let dir = session_dir(&demo);
        std::fs::write(
            dir.join("device-unlock.refused.json"),
            json!({ "version": 1, "slot": label, "vaultId": "00".repeat(32) }).to_string(),
        )
        .unwrap();
        store
            .entries
            .lock()
            .unwrap()
            .insert(label.clone(), Zeroizing::new(vec![9; 32]));
        demo.ok(command, args);
        assert_eq!(set_aside(&dir), Vec::<String>::new(), "{command}");
        assert!(
            !store.entries.lock().unwrap().contains_key(&label),
            "{command}"
        );
    }
}

#[test]
fn the_biometric_item_unlocks_until_a_new_enrollment_and_never_for_the_phrase() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.err(
        "set_pin_biometric",
        json!({ "pin": OTHER, "on": true, "prompt": prompt() }),
        "app.pin_wrong",
    );
    let status = demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    assert_eq!(status["biometricUnlock"], true, "{status}");
    demo.ok("lock", json!({}));
    let bio = json!({ "mixingOnly": false, "prompt": prompt() });
    // A cancelled prompt counts no PIN attempt.
    store.then(Outcome::Cancel);
    demo.err(
        "unlock_with_biometrics",
        bio.clone(),
        "app.device_unlock_cancelled",
    );
    assert_eq!(
        demo.ok("unlock_with_biometrics", bio.clone())["state"],
        "unlocked"
    );
    // A spend grant takes the biometric item; the recovery phrase does not.
    let biometric = json!({ "kind": "biometric", "prompt": prompt() });
    demo.err(
        "authorize",
        json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": biometric }),
        "app.pin_required",
    );
    demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "pin", "pin": PIN } }),
    );
    demo.err(
        "destroy_vault",
        json!({ "credential": biometric }),
        "app.pin_required",
    );
    // A new fingerprint invalidates it: it goes, and the PIN still opens the wallet.
    demo.ok("lock", json!({}));
    store.enroll_new_biometric();
    demo.err("unlock_with_biometrics", bio, "app.pin_biometric_changed");
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["biometricUnlock"],
        false
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

#[test]
fn a_wallet_never_backed_up_keeps_its_pin_past_the_tenth_wrong_one() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet_backed_up(&store, &clock, false);
    for n in 1..=PIN_MAX_ATTEMPTS + 3 {
        clock.advance_secs(10 * 86_400 * 40);
        let e = unlock_pin(&demo, OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
        // No count of attempts left: none of them destroys.
        assert_eq!(e["data"]["attemptsLeft"], Value::Null, "attempt {n}");
    }
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["keyLost"], false, "{status}");
    assert_eq!(status["pinAttemptsLeft"], Value::Null, "{status}");
    assert!(pin_entries(&store).iter().any(|l| l.starts_with("dw-pin-")));
    // The longest wait, then the right PIN opens it.
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");
    clock.advance_secs(dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 1));
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

#[test]
fn a_wallet_made_after_the_earlier_list_was_taken_is_never_adopted_as_backed_up() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    let new = created["walletId"].as_str().unwrap();
    let pending = json!({ "walletId": new, "state": "pending" });
    let verified = json!({ "walletId": wallet, "state": "verified" });
    let facts = demo.ok("phrase_backups", json!({}));
    assert!(facts.as_array().unwrap().contains(&pending), "{facts}");
    // The earlier list is taken once: a second call adopts nothing.
    let facts = demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    assert!(facts.as_array().unwrap().contains(&pending), "{facts}");
    assert!(facts.as_array().unwrap().contains(&verified), "{facts}");
    demo.ok("lock", json!({}));
    // So the PIN's last attempt destroys nothing and no count is said.
    for n in 1..PIN_MAX_ATTEMPTS + 2 {
        clock.advance_secs(10 * 86_400 * 40);
        let e = unlock_pin(&demo, OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
        assert_eq!(e["data"]["attemptsLeft"], Value::Null, "attempt {n}");
    }
}

/// A phrase check that was passed and never saved lets no wrong PIN destroy the PIN; saved, by the
/// next attempt, it does.
#[test]
fn a_phrase_backup_that_is_not_saved_lets_no_wrong_pin_destroy() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
    let wrong = || {
        clock.advance_secs(10 * 86_400 * 40);
        unlock_pin(&demo, OTHER).unwrap_err()
    };
    with_record_failing(&demo, || {
        unlock_pin(&demo, PIN).unwrap();
        back_up(&demo, &wallet, &mnemonic);
        assert_eq!(backup_state(&demo), json!("verified"));
        demo.ok("lock", json!({}));
        for n in 1..PIN_MAX_ATTEMPTS + 2 {
            let e = wrong();
            assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
            // Said before each try all the same: with the check saved, the last one destroys. While it
            // isn't, that last one stays ahead.
            let left = PIN_MAX_ATTEMPTS - n.min(PIN_MAX_ATTEMPTS - 1);
            let status = demo.ok("device_unlock_status", json!({}));
            assert_eq!(
                status["pinAttemptsLeft"],
                json!(left),
                "attempt {n}: {status}"
            );
        }
    });
    let saved = || std::fs::read_to_string(backup_record(&demo)).unwrap();
    assert!(!saved().contains("verified"));
    assert_eq!(code(&wrong()), "app.pin_destroyed");
    assert!(saved().contains("verified"));
}

/// The phone lost only the PIN's key, and the phrase check that was passed is not saved: the
/// biometric item still opens the wallet, stays, and sets a new PIN. Once the check is saved, the
/// lost PIN counts as destroyed, as on any backed-up wallet.
#[test]
fn a_phrase_backup_that_is_not_saved_keeps_the_biometric_item() {
    for resets in [true, false] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
        unlock_pin(&demo, PIN).unwrap();
        demo.ok(
            "set_pin_biometric",
            json!({ "pin": PIN, "on": true, "prompt": prompt() }),
        );
        let by_biometric = || {
            demo.call(
                "unlock_with_biometrics",
                json!({ "mixingOnly": false, "prompt": prompt() }),
            )
        };
        with_record_failing(&demo, || {
            back_up(&demo, &wallet, &mnemonic);
            demo.ok("lock", json!({}));
            let seal = (pin_entries(&store).into_iter())
                .find(|l| l.starts_with("dw-pin-"))
                .unwrap();
            store.entries.lock().unwrap().remove(&seal);
            // The lock screen offers it.
            let status = demo.ok("device_unlock_status", json!({}));
            assert_eq!(
                (&status["biometricUnlock"], &status["keyLost"]),
                (&json!(true), &json!(false)),
                "{status}"
            );
            assert_eq!(by_biometric().unwrap()["state"], "unlocked");
            demo.ok("lock", json!({}));
            assert_eq!(by_biometric().unwrap()["state"], "unlocked");
            assert!(has_biometric_item(&store));
            if resets {
                demo.ok(
                    "reset_pin_with_biometric",
                    json!({ "newPin": NEW_PIN, "prompt": prompt() }),
                );
            }
            demo.ok("lock", json!({}));
        });
        if resets {
            assert_eq!(unlock_pin(&demo, NEW_PIN).unwrap()["state"], "unlocked");
        } else {
            assert_eq!(code(&by_biometric().unwrap_err()), "app.pin_destroyed");
            assert!(!has_biometric_item(&store));
        }
    }
}

/// Where `demo` keeps the record of what was backed up.
fn backup_record(demo: &Demo) -> std::path::PathBuf {
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    session.data_dir().join(crate::phrase_backup::FILE)
}

/// Runs `f` while the record can't be saved.
fn with_record_failing<T>(demo: &Demo, f: impl FnOnce() -> T) -> T {
    let blocker = backup_record(demo).with_extension("json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let out = f();
    std::fs::remove_dir(&blocker).unwrap();
    out
}

const TYPED: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

fn import(demo: &Demo, phrase: &str) -> Result<Value, Value> {
    demo.call(
        "import_wallet",
        json!({ "mnemonic": phrase, "bip39Passphrase": null, "options": { "birthHeight": 0 } }),
    )
}

#[test]
fn a_vault_is_not_created_when_its_backup_record_cannot_be_saved() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    for (command, args) in vault_makers() {
        with_record_failing(&demo, || demo.err(command, args, "storage"));
        assert_eq!(
            demo.ok("lock_status", json!({}))["state"],
            "noVault",
            "{command}"
        );
        assert!(store.entries.lock().unwrap().is_empty(), "{command}");
    }
    demo.ok("create_vault_with_pin", json!({ "pin": PIN }));
}

#[test]
fn a_wallet_is_not_imported_when_its_backup_record_cannot_be_saved() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_pin", json!({ "pin": PIN }));
    let e = with_record_failing(&demo, || import(&demo, TYPED)).unwrap_err();
    assert_eq!(code(&e), "storage", "{e}");
    assert_eq!(demo.ok("list_wallets", json!({})), json!([]));
    assert_eq!(demo.ok("phrase_backups", json!({})), json!([]));
    let wallet = import(&demo, TYPED).unwrap();
    assert_eq!(
        demo.ok("phrase_backups", json!({})),
        json!([{ "walletId": wallet, "state": "verified" }])
    );
}

#[test]
fn an_import_that_is_refused_leaves_the_backup_record_as_it_was() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
    demo.behind_lock_gate();
    let facts = json!([{ "walletId": wallet, "state": "pending" }]);
    // Locked: the vault takes no secret.
    import(&demo, TYPED).unwrap_err();
    assert_eq!(demo.ok("phrase_backups", json!({})), facts);
    unlock_pin(&demo, PIN).unwrap();
    // Typing the phrase of a wallet that is there is no backup.
    import(&demo, &mnemonic).unwrap_err();
    import(&demo, "not a phrase").unwrap_err();
    assert_eq!(demo.ok("phrase_backups", json!({})), facts);
    // Nor does it undo one.
    back_up(&demo, &wallet, &mnemonic);
    import(&demo, &mnemonic).unwrap_err();
    assert_eq!(
        demo.ok("phrase_backups", json!({})),
        json!([{ "walletId": wallet, "state": "verified" }])
    );
}

/// A vault and a wallet whose saves both failed, as an earlier build let them: the renderer finds
/// no record and hands over its list. Nobody backed the wallet up, so ten wrong PINs only wait.
#[test]
fn a_phone_wallet_without_a_backup_record_keeps_its_key_through_ten_wrong_pins() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, false);
    demo.behind_lock_gate();
    std::fs::remove_file(backup_record(&demo)).unwrap();
    assert_eq!(demo.ok("phrase_backups", json!({})), json!([]));
    assert_eq!(
        demo.ok("adopt_phrase_backups", json!({ "later": [] })),
        json!([{ "walletId": wallet, "state": "pending" }])
    );
    for n in 1..PIN_MAX_ATTEMPTS + 2 {
        clock.advance_secs(10 * 86_400 * 40);
        let e = unlock_pin(&demo, OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// The desktop has no attempt limit that destroys anything: a wallet from before the record,
/// which the earlier list does not name, stays backed up.
#[test]
fn a_desktop_wallet_from_before_the_record_stays_backed_up() {
    let demo = Demo::new();
    demo.open();
    demo.ok("create_vault", json!({ "passphrase": "typed" }));
    let wallet =
        |demo: &Demo| demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    let (checked, later) = (wallet(&demo), wallet(&demo));
    std::fs::remove_file(backup_record(&demo)).unwrap();
    let facts = demo.ok("adopt_phrase_backups", json!({ "later": [later] }));
    let facts = facts.as_array().unwrap();
    assert!(facts.contains(&json!({ "walletId": checked, "state": "verified" })));
    assert!(facts.contains(&json!({ "walletId": later, "state": "pending" })));
}

#[test]
fn a_backed_up_wallet_reports_its_attempts_left_from_the_first_wrong_one() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet_backed_up(&store, &clock, true);
    let left = |demo: &Demo| demo.ok("device_unlock_status", json!({}))["pinAttemptsLeft"].clone();
    assert_eq!(left(&demo), Value::Null);
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        unlock_pin(&demo, OTHER).unwrap_err();
        // U4: told from the first wrong one, not only the last few.
        assert_eq!(left(&demo), json!(PIN_MAX_ATTEMPTS - n), "after {n} wrong");
    }
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_destroyed"
    );
    assert_eq!(left(&demo), Value::Null);
}

#[test]
fn a_revealed_phrase_counts_as_backed_up_only_once_its_check_is_answered() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
    unlock_pin(&demo, PIN).unwrap();
    let words: Vec<&str> = mnemonic.split(' ').collect();
    let reveal = |demo: &Demo| {
        let grant = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "pin", "pin": PIN } }),
        );
        demo.ok(
            "reveal_mnemonic",
            json!({ "walletId": wallet, "grantId": grant["id"] }),
        )
    };
    let at = |revealed: &Value| -> (String, Vec<String>) {
        let positions = revealed["check"]["positions"].as_array().unwrap();
        assert_eq!(positions.len(), 4);
        (
            revealed["check"]["ticket"].as_str().unwrap().to_owned(),
            positions
                .iter()
                .map(|p| words[p.as_u64().unwrap() as usize].to_owned())
                .collect(),
        )
    };
    let (ticket, mut answers) = at(&reveal(&demo));
    answers.reverse();
    if answers.windows(2).all(|w| w[0] == w[1]) {
        answers[0] = "zoo".into();
    }
    demo.err(
        "confirm_phrase_backup",
        json!({ "ticket": ticket, "words": answers }),
        "invalid_argument",
    );
    assert_eq!(demo.ok("phrase_backups", json!({}))[0]["state"], "pending");
    let (ticket, answers) = at(&reveal(&demo));
    demo.ok(
        "confirm_phrase_backup",
        json!({ "ticket": ticket, "words": answers }),
    );
    let backups = demo.ok("phrase_backups", json!({}));
    assert_eq!(
        backups,
        json!([{ "walletId": wallet, "state": "verified" }])
    );
    // Used once.
    demo.err(
        "confirm_phrase_backup",
        json!({ "ticket": ticket, "words": answers }),
        "invalid_argument",
    );
}

/// The phone's prompt for a payment says what the payment pays, read by the
/// engine from the draft, whatever words the window sent; the grant it gives
/// signs that payment only.
#[test]
fn a_payments_prompt_says_the_payment_it_approves() {
    const TO: &str = "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    let words = |language: Option<&str>| json!({ "title": "Unlock wallet", "subtitle": "Nothing is sent", "cancel": "Use PIN", "language": language });
    let said = || {
        let p = store.last_prompt.lock().unwrap().take().expect("a prompt");
        (p.title, p.subtitle.unwrap_or_default(), p.cancel)
    };
    tauri::async_runtime::block_on(async {
        let session = demo.state().session().await.unwrap();
        let id = crate::state::parse_wallet_id(&wallet).unwrap();
        for seed in [1, 2] {
            dw_engine::test_support::credit_confirmed_coin(&session, id, seed, 200_000_000)
                .await
                .unwrap();
        }
    });
    let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet }));
    let pay = |amount: u64, more: Value| {
        let mut to = vec![
            json!({ "address": TO, "amount": amount, "subtractFeeFromAmount": false, "label": null, "message": null }),
        ];
        to.extend(more.as_array().cloned().unwrap_or_default());
        demo.ok(
            "draft_set_recipients",
            json!({ "draft": draft, "recipients": to, "payee": null, "acceptEarlier": [] }),
        );
    };
    let purpose = |gets: u64, max: u64| json!({ "kind": "payment", "maxDuffs": max, "to": { "kind": "draft", "draft": draft, "receivedDuffs": gets } });
    let ask = |gets: u64, max: u64, language: Option<&str>| {
        demo.call(
            "authorize",
            json!({ "purpose": purpose(gets, max), "walletId": wallet, "credential": { "kind": "biometric", "prompt": words(language) } }),
        )
    };
    pay(150_000_000, json!([]));
    let grant = ask(150_000_000, 150_010_000, None).unwrap();
    assert_eq!(grant["purpose"], purpose(150_000_000, 150_010_000));
    assert_eq!(
        said(),
        (
            "Send 1.50 tDASH".into(),
            "to yQWsoTNJ…hPaWz29n".into(),
            "Use PIN".into()
        )
    );
    ask(150_000_000, 150_010_000, Some("de")).unwrap();
    assert_eq!(said().0, "1.50 tDASH senden");
    // The payment changed: the grant is no longer for it, and stays unused.
    pay(
        150_000_000,
        json!([{ "address": "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", "amount": 5_000_000, "subtractFeeFromAmount": false, "label": null, "message": null }]),
    );
    demo.err(
        "draft_prepare",
        json!({ "draft": draft, "grantId": grant["id"] }),
        "send.grant_invalid",
    );
    // Over the biometric's own prompt it says the first payee and how many more.
    ask(155_000_000, 155_010_000, None).unwrap();
    let (title, to, _) = said();
    assert_eq!(
        (title.as_str(), to.as_str()),
        ("Send 1.55 tDASH", "to yQWsoTNJ…hPaWz29n +1")
    );
    // The page's cap counts change to an address of the wallet's own, which
    // doesn't leave: the grant takes the payment and its largest fee alone.
    let own = demo.ok("current_receive_address", json!({ "walletId": wallet }));
    demo.ok(
        "draft_set_change",
        json!({ "draft": draft, "change": { "kind": "address", "address": own["address"] } }),
    );
    let grant = ask(155_000_000, 500_000_000, None).unwrap();
    assert_eq!(grant["purpose"], purpose(155_000_000, 165_000_000));
    assert_eq!(said().0, "Send 1.55 tDASH");
}

/// The amount the phone's prompt says is the one the payment's review says
/// the payee gets: with the fee taken out of it, and for a transaction with
/// change and a data output, neither of which anyone is paid.
#[test]
fn a_payments_prompt_says_what_its_review_says_the_payee_gets() {
    const TO: &str = "yQWsoTNJq59DqBg4Z2Qup3k3qchPaWz29n";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    tauri::async_runtime::block_on(async {
        let session = demo.state().session().await.unwrap();
        let id = crate::state::parse_wallet_id(&wallet).unwrap();
        dw_engine::test_support::credit_coin_with_its_transaction(&session, id, 1, 200_000_000)
            .await
            .unwrap();
    });
    let said = |to: Value, max: u64| {
        demo.ok(
            "authorize",
            json!({
                "purpose": { "kind": "payment", "maxDuffs": max, "to": to },
                "walletId": wallet,
                "credential": { "kind": "biometric", "prompt": prompt() },
            }),
        );
        let p = store.last_prompt.lock().unwrap().take().expect("a prompt");
        (p.title, p.subtitle.unwrap_or_default())
    };
    let words = |duffs: u64| {
        let send = format!("Send {}", crate::payment_words::amount(duffs, "testnet"));
        (send, "to yQWsoTNJ…hPaWz29n".to_owned())
    };
    let draft = |amount: u64, subtract_fee: bool| {
        let draft = demo.ok("new_tx_draft", json!({ "walletId": wallet }));
        demo.ok(
            "draft_set_recipients",
            json!({ "draft": draft, "recipients": [{ "address": TO, "amount": amount, "subtractFeeFromAmount": subtract_fee, "label": null, "message": null }], "payee": null, "acceptEarlier": [] }),
        );
        draft
    };
    let d = draft(150_000_000, true);
    let review = demo.ok("draft_estimate", json!({ "draft": d }));
    let gets = review["totalSent"].as_u64().unwrap();
    assert!(gets < 150_000_000, "{review}");
    assert_eq!(
        said(
            json!({ "kind": "draft", "draft": d, "receivedDuffs": gets }),
            150_000_000
        ),
        words(gets)
    );
    // The fee is another than the one reviewed, and so is what the payee
    // gets: refused before anything is asked for.
    demo.ok(
        "draft_set_fee",
        json!({ "draft": d, "fee": { "kind": "perKb", "duffsPerKb": 200_000 } }),
    );
    demo.err(
        "authorize",
        json!({
            "purpose": { "kind": "payment", "maxDuffs": 150_000_000, "to": { "kind": "draft", "draft": d, "receivedDuffs": gets } },
            "walletId": wallet,
            "credential": { "kind": "biometric", "prompt": prompt() },
        }),
        "send.grant_invalid",
    );
    assert!(store.last_prompt.lock().unwrap().is_none());

    let d = draft(150_000_000, false);
    let psbt = demo.ok("draft_create_unsigned", json!({ "draft": d }));
    let mut psbt = dw_psbt::parse(psbt.as_str().unwrap().as_bytes()).unwrap();
    psbt.unsigned_tx.output.push(dashcore::TxOut {
        value: 0,
        script_pubkey: dashcore::ScriptBuf::new_op_return(&[7; 20]),
    });
    psbt.outputs.push(Default::default());
    let psbt = dw_psbt::to_base64(&psbt);
    let review = demo.ok("analyze_psbt", json!({ "walletId": wallet, "psbt": psbt }));
    assert_eq!(review["outputs"].as_array().unwrap().len(), 3, "{review}");
    assert_eq!(review["externalSent"], json!(150_000_000));
    let total = review["total"].as_u64().unwrap();
    assert!(total > 150_000_000, "{review}");
    assert_eq!(
        said(json!({ "kind": "psbt", "psbt": psbt }), total),
        words(150_000_000)
    );
}

#[test]
fn connecting_an_app_and_masternode_operations_take_the_pin_never_the_biometric() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    let biometric = json!({ "kind": "biometric", "prompt": prompt() });
    for purpose in [
        json!({ "kind": "masternodeOp", "maxDuffs": 1000 }),
        json!({ "kind": "appConnect", "maxCredits": "1000", "request": "00".repeat(20), "plan": "00".repeat(32) }),
    ] {
        demo.err(
            "authorize",
            json!({ "purpose": purpose, "walletId": wallet, "credential": biometric }),
            "app.pin_required",
        );
    }
}

#[test]
fn a_store_failure_is_never_a_destroyed_pin_and_an_invalidated_key_says_so() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    demo.ok("lock", json!({}));
    // The store answers "key lost" for the seal while it holds it: a store failure.
    store
        .bound_failures
        .lock()
        .unwrap()
        .push_back(("dw-pin-".into(), DeviceStoreError::KeyLost("busy".into())));
    let e = unlock_pin(&demo, PIN).unwrap_err();
    assert_ne!(code(&e), "app.pin_destroyed", "{e}");
    assert!(
        pin_entries(&store)
            .iter()
            .any(|l| l.starts_with("dw-biounlock-pin-"))
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    demo.ok("lock", json!({}));
    // The store invalidated the seal's key (the screen lock was removed): said as such,
    // nothing deleted, and the biometric item still opens the wallet.
    let seal = pin_entries(&store)
        .into_iter()
        .find(|l| l.starts_with("dw-pin-"))
        .unwrap();
    store.invalidated.lock().unwrap().push(seal);
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.pin_invalidated"
    );
    assert!(
        pin_entries(&store)
            .iter()
            .any(|l| l.starts_with("dw-biounlock-pin-"))
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (status["keyLost"].clone(), status["biometricUnlock"].clone()),
        (json!(false), json!(true)),
        "{status}"
    );
    assert_eq!(
        demo.ok(
            "unlock_with_biometrics",
            json!({ "mixingOnly": false, "prompt": prompt() })
        )["state"],
        "unlocked"
    );
}

/// A PIN wallet with the PIN's biometric item on, locked; its seal's label.
fn pin_wallet_with_biometric(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
    backed_up: bool,
) -> (Demo, String) {
    let (demo, ..) = pin_wallet_backed_up(store, clock, backed_up);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    demo.ok("lock", json!({}));
    let seal = pin_entries(store)
        .into_iter()
        .find(|l| l.starts_with("dw-pin-"))
        .unwrap();
    (demo, seal)
}

fn has_biometric_item(store: &FakeStore) -> bool {
    pin_entries(store)
        .iter()
        .any(|l| l.starts_with("dw-biounlock-pin-"))
}

const NEW_PIN: &str = "135790";

#[test]
fn an_invalidated_pin_is_set_again_with_the_biometric_and_only_then() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, seal) = pin_wallet_with_biometric(&store, &clock, true);
    // A PIN that works is never replaced by the biometric: Change PIN takes the PIN.
    demo.err(
        "reset_pin_with_biometric",
        json!({ "newPin": NEW_PIN, "prompt": prompt() }),
        "app.pin_required",
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    demo.ok("lock", json!({}));
    // Wrong PINs start a wait; then the store invalidates the seal's key: the PIN says so at once,
    // and the biometric sets a new PIN, in a new slot.
    for _ in 0..3 {
        clock.advance_secs(86_400);
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong"
        );
    }
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");
    store.invalidated.lock().unwrap().push(seal.clone());
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.pin_invalidated"
    );
    let status = demo.ok(
        "reset_pin_with_biometric",
        json!({ "newPin": NEW_PIN, "prompt": prompt() }),
    );
    assert_eq!(status["keyLost"], false, "{status}");
    assert!(!pin_entries(&store).contains(&seal));
    assert!(has_biometric_item(&store));
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wrong");
    assert_eq!(unlock_pin(&demo, NEW_PIN).unwrap()["state"], "unlocked");
    demo.ok("lock", json!({}));
    // And once more it works, the biometric can't set it again.
    demo.err(
        "reset_pin_with_biometric",
        json!({ "newPin": PIN, "prompt": prompt() }),
        "app.pin_required",
    );
}

/// The screen that says a wallet is lost tells of deleting the app: a biometric item the store can't
/// answer for just now may still open it.
#[test]
fn a_wallet_is_not_lost_while_its_biometric_item_cannot_be_read() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, seal) = pin_wallet_with_biometric(&store, &clock, false);
    store.invalidated.lock().unwrap().push(seal);
    let biometric = (pin_entries(&store).into_iter())
        .find(|l| l.starts_with("dw-biounlock-pin-"))
        .unwrap();
    let lost_and_biometric = || {
        let status = demo.ok("device_unlock_status", json!({}));
        (status["keyLost"].clone(), status["biometricUnlock"].clone())
    };
    store.unreadable.lock().unwrap().push(biometric.clone());
    assert_eq!(lost_and_biometric(), (json!(false), json!(false)));
    store.unreadable.lock().unwrap().clear();
    assert_eq!(lost_and_biometric(), (json!(false), json!(true)));
    // Nor while the file that names the item can't be read.
    let index = session_dir(&demo).join("pin-biometric.json");
    let aside = index.with_extension("aside");
    std::fs::rename(&index, &aside).unwrap();
    std::fs::create_dir(&index).unwrap();
    assert_eq!(lost_and_biometric(), (json!(false), json!(false)));
    std::fs::remove_dir(&index).unwrap();
    std::fs::rename(&aside, &index).unwrap();
    store.entries.lock().unwrap().remove(&biometric);
    assert_eq!(lost_and_biometric(), (json!(true), json!(false)));
}

#[test]
fn a_gone_seal_deletes_the_biometric_item_only_on_a_backed_up_wallet() {
    // Never backed up: the PIN can't open it, nothing goes, the biometric opens it and can set
    // a new PIN.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, seal) = pin_wallet_with_biometric(&store, &clock, false);
    store.entries.lock().unwrap().remove(&seal);
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.pin_invalidated"
    );
    assert!(has_biometric_item(&store));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (status["keyLost"].clone(), status["biometricUnlock"].clone()),
        (json!(false), json!(true)),
        "{status}"
    );
    assert_eq!(
        demo.ok(
            "unlock_with_biometrics",
            json!({ "mixingOnly": false, "prompt": prompt() })
        )["state"],
        "unlocked"
    );
    demo.ok("lock", json!({}));
    demo.ok(
        "reset_pin_with_biometric",
        json!({ "newPin": NEW_PIN, "prompt": prompt() }),
    );
    assert_eq!(unlock_pin(&demo, NEW_PIN).unwrap()["state"], "unlocked");
    // Backed up: a gone seal is a destroyed PIN, and its biometric item goes with it.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, seal) = pin_wallet_with_biometric(&store, &clock, true);
    store.entries.lock().unwrap().remove(&seal);
    assert_eq!(
        code(&unlock_pin(&demo, PIN).unwrap_err()),
        "app.pin_destroyed"
    );
    assert!(!has_biometric_item(&store));
    assert_eq!(demo.ok("device_unlock_status", json!({}))["keyLost"], true);
}

#[test]
fn a_seal_from_a_newer_build_is_kept_and_its_biometric_item_too() {
    for backed_up in [true, false] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, seal) = pin_wallet_with_biometric(&store, &clock, backed_up);
        store.entries.lock().unwrap().get_mut(&seal).unwrap()[0] += 1;
        let e = unlock_pin(&demo, PIN).unwrap_err();
        assert_ne!(code(&e), "app.pin_destroyed", "{e}");
        assert!(pin_entries(&store).contains(&seal));
        assert!(has_biometric_item(&store));
    }
}

/// Asks the PIN probe until it answers (at most 20 s): the answer, and the asks that said "unknown".
fn probe_answer(demo: &Demo) -> (Value, usize) {
    let until = Instant::now() + Duration::from_secs(20);
    let mut unknown = 0;
    loop {
        let answer = demo.ok("device_unlock_pin_probe", json!({}));
        if answer["pinUnknown"] != true {
            return (answer, unknown);
        }
        unknown += 1;
        assert!(Instant::now() < until, "the probe never answered");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits (at most 20 s) until `done`.
fn eventually(done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < until, "not in 20 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A phone whose store can't keep a PIN's items (no secure hardware, as the Android emulator) says
/// so before any PIN is asked for, whatever its lock screen: a screen lock would not help, and the
/// device lock can't be offered either. The probe leaves nothing behind.
#[test]
fn a_phone_without_secure_hardware_says_so_before_a_pin_is_asked() {
    for lock in [None, Some(DeviceUnavailableReason::NoSecureLockScreen)] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        store.set_unavailable(lock);
        let (answer, _) = probe_answer(&demo);
        assert_eq!(answer.get("pinReason"), None, "{lock:?}: {answer}");
        *store.no_bound_hardware.lock().unwrap() = true;
        demo.handle()
            .state::<AppState>()
            .device
            .install(Arc::clone(&store) as Arc<dyn crate::device_unlock::DeviceSecretStore>);
        let (answer, _) = probe_answer(&demo);
        assert_eq!(answer["pinReason"], "noHardware", "{lock:?}: {answer}");
        let status = demo.ok("device_unlock_status", json!({}));
        assert_eq!(
            (
                &status["pinReason"],
                &status["reason"],
                &status["available"]
            ),
            (&json!("noHardware"), &json!("noHardware"), &json!(false)),
            "{lock:?}: {status}"
        );
        assert!(store.entries.lock().unwrap().is_empty(), "{lock:?}");
    }
}

/// Only a lasting answer is kept: the probe meeting a locked keychain (which reads as no screen
/// lock) or a store error says nothing, so the PIN stays on offer and the next request asks again;
/// no secure hardware is kept for the process, with no second probe.
#[test]
fn only_a_lasting_probe_answer_is_kept() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let probes = || store.probe_count();
    let start = probes();
    store.probe_failures.lock().unwrap().extend([
        DeviceStoreError::Unavailable(DeviceUnavailableReason::NoSecureLockScreen),
        DeviceStoreError::Failed("the keychain is locked".into()),
        DeviceStoreError::Unavailable(DeviceUnavailableReason::NoHardware),
    ]);
    for asked in 1..=2 {
        let (answer, _) = probe_answer(&demo);
        assert_eq!(answer.get("pinReason"), None, "{answer}");
        assert_eq!(probes(), start + asked);
    }
    for _ in 0..2 {
        let (answer, _) = probe_answer(&demo);
        assert_eq!(answer["pinReason"], "noHardware", "{answer}");
        assert_eq!(probes(), start + 3);
    }
}

/// A probe whose item was kept but not deleted is a lasting "can": the PIN stays on offer, no item
/// is written again (no new key each request), and each request deletes the item again, in the
/// background on the probe's own worker, until it goes. A status deletes nothing.
#[test]
fn a_probe_item_left_behind_is_deleted_again_never_written_again() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let probe = crate::device_unlock::PIN_PROBE.to_owned();
    store.refuse_delete.lock().unwrap().push(probe.clone());
    let probes = || store.probe_count();
    let left = || store.entries.lock().unwrap().contains_key(&probe);
    let start = probes();
    let (answer, _) = probe_answer(&demo);
    assert_eq!(answer.get("pinReason"), None, "{answer}");
    for _ in 0..3 {
        let answer = demo.ok("device_unlock_pin_probe", json!({}));
        assert_eq!(
            (&answer["pinUnknown"], answer.get("pinReason")),
            (&json!(false), None),
            "{answer}"
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(left());
    }
    assert_eq!(probes(), start + 1);
    store.refuse_delete.lock().unwrap().clear();
    demo.ok("device_unlock_status", json!({}));
    std::thread::sleep(Duration::from_millis(50));
    assert!(left(), "a status deletes nothing");
    demo.ok("device_unlock_pin_probe", json!({}));
    eventually(|| !left());
    demo.ok("device_unlock_pin_probe", json!({}));
    assert_eq!(probes(), start + 1);
}

/// A probe asked before the phone's store is installed (the shell installs it once the app is
/// ready) answers for the placeholder store, which is not a phone; once the store is installed the
/// next request asks it, and a probe of the old store still out then keeps nothing.
#[test]
fn a_probe_of_a_replaced_store_keeps_nothing() {
    let answer = |device: &crate::device_unlock::DeviceUnlock| {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            match device.pin_probe() {
                PinProbe::Unknown => {
                    assert!(Instant::now() < until, "the probe never answered");
                    std::thread::sleep(Duration::from_millis(10));
                }
                known => return known,
            }
        }
    };
    let device = Arc::new(crate::device_unlock::DeviceUnlock::default());
    assert_eq!(
        answer(&device),
        PinProbe::Cannot(DeviceUnavailableReason::NotSupported)
    );
    let phone = FakeStore::new();
    device.install(Arc::clone(&phone) as Arc<dyn crate::device_unlock::DeviceSecretStore>);
    assert_eq!(answer(&device), PinProbe::Can);
    assert_eq!(phone.probe_count(), 1);

    // Installed while a probe of the old store is out: its "not a phone" is not kept.
    let old = FakeStore::new();
    old.probe_failures
        .lock()
        .unwrap()
        .push_back(DeviceStoreError::Unavailable(
            DeviceUnavailableReason::NotSupported,
        ));
    let device = Arc::new(crate::device_unlock::DeviceUnlock::default());
    device.install(Arc::clone(&old) as Arc<dyn crate::device_unlock::DeviceSecretStore>);
    let new = FakeStore::new();
    let (installed_tx, installed_rx) = std::sync::mpsc::channel();
    *old.during_probe.lock().unwrap() = Some(Box::new({
        let (device, new) = (Arc::clone(&device), Arc::clone(&new));
        move || {
            device.install(new as Arc<dyn crate::device_unlock::DeviceSecretStore>);
            installed_tx.send(()).unwrap();
        }
    }));
    assert_eq!(device.pin_probe(), PinProbe::Unknown);
    installed_rx.recv_timeout(Duration::from_secs(20)).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(answer(&device), PinProbe::Can);
    assert_eq!(answer(&device), PinProbe::Can);
    assert_eq!(new.probe_count(), 1);
}

/// A probe that never returns: every request answers "unknown" at once, and no other probe starts:
/// a wedged store is not written again and again.
#[test]
fn a_probe_that_never_answers_holds_no_request() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let held = store.hold_probes();
    let ask = || {
        let answer = promptly(&demo, &held, "device_unlock_pin_probe", json!({})).unwrap();
        assert_eq!(answer["pinUnknown"], true, "{answer}");
    };
    ask();
    eventually(|| store.probe_held());
    for _ in 0..3 {
        ask();
    }
    assert!(store.probe_held(), "still held");
    assert_eq!(store.probe_count(), 1, "one probe");
}

/// The three answers reach the renderer apart: "unknown" (`pinUnknown`) while the probe is out,
/// then "can" (neither field), and "cannot" (`pinReason`). A status says only what the probe
/// already answered.
#[test]
fn the_probe_tells_unknown_can_and_cannot_apart() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pinUnknown"], status.get("pinReason")),
        (&json!(true), None),
        "{status}"
    );
    assert_eq!(store.probe_count(), 0, "a status starts no probe");
    let held = store.hold_probes();
    let answer = demo.ok("device_unlock_pin_probe", json!({}));
    assert_eq!(
        (&answer["pinUnknown"], answer.get("pinReason")),
        (&json!(true), None),
        "{answer}"
    );
    held.send(()).unwrap();
    let (answer, _) = probe_answer(&demo);
    assert_eq!(
        (&answer["pinUnknown"], answer.get("pinReason")),
        (&json!(false), None),
        "{answer}"
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pinUnknown"], status.get("pinReason")),
        (&json!(false), None),
        "{status}"
    );
    *store.no_bound_hardware.lock().unwrap() = true;
    demo.handle()
        .state::<AppState>()
        .device
        .install(Arc::clone(&store) as Arc<dyn crate::device_unlock::DeviceSecretStore>);
    let (answer, _) = probe_answer(&demo);
    assert_eq!(
        (&answer["pinUnknown"], &answer["pinReason"]),
        (&json!(false), &json!("noHardware")),
        "{answer}"
    );
}

/// A PIN the store refuses to keep (no secure hardware): no vault is made, and nothing the PIN made
/// is left, neither the index nor a temporary file nor a store item, and no file holds the PIN.
/// The device lock refused for want of a screen lock leaves nothing either.
#[test]
fn a_pin_the_store_cannot_keep_leaves_nothing_behind() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    *store.no_bound_hardware.lock().unwrap() = true;
    demo.err(
        "create_vault_with_pin",
        json!({ "pin": PIN }),
        "app.pin_unavailable",
    );
    store.set_unavailable(Some(DeviceUnavailableReason::NoSecureLockScreen));
    demo.err(
        "create_vault_with_device",
        json!({ "prompt": prompt() }),
        "app.device_unlock_unavailable",
    );
    assert_eq!(demo.ok("lock_status", json!({}))["state"], "noVault");
    assert!(store.entries.lock().unwrap().is_empty());
    let dir = session_dir(&demo);
    let mut files = vec![dir.clone()];
    while let Some(at) = files.pop() {
        for entry in std::fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                !name.starts_with("pin-unlock.")
                    && !name.starts_with("device-unlock.")
                    && !name.ends_with(".tmp"),
                "{}",
                path.display()
            );
            if path.is_dir() {
                files.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                assert!(
                    !bytes.windows(PIN.len()).any(|w| w == PIN.as_bytes()),
                    "{} holds the PIN",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn wipe_takes_the_pin_and_forgets_every_item() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    demo.err(
        "authorize",
        json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": { "kind": "biometric", "prompt": prompt() } }),
        "app.pin_required",
    );
    let wipe = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": { "kind": "pin", "pin": PIN } }),
    );
    demo.ok(
        "remove_wallet",
        json!({ "walletId": wallet, "grantId": wipe["id"], "accounts": [] }),
    );
    demo.err(
        "destroy_vault",
        json!({ "credential": { "kind": "pin", "pin": OTHER } }),
        "app.pin_wrong",
    );
    demo.ok(
        "destroy_vault",
        json!({ "credential": { "kind": "pin", "pin": PIN } }),
    );
    assert!(
        store
            .entries
            .lock()
            .unwrap()
            .keys()
            .all(|l| !l.starts_with("dw-pin") && !l.starts_with("dw-biounlock-pin-")),
        "{:?}",
        store.entries.lock().unwrap().keys().collect::<Vec<_>>()
    );
}

#[test]
fn the_pin_commands_are_granted_and_redact_the_pin() {
    let caps = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/capabilities/vault.json"
    ))
    .unwrap();
    for cmd in [
        "create-vault-with-pin",
        "unlock-with-pin",
        "change-pin",
        "pin-to-passphrase",
        "passphrase-to-pin",
        "device-to-pin",
        "recover-with-pin",
        "set-pin-biometric",
    ] {
        assert!(caps.contains(&format!("\"allow-{cmd}\"")), "{cmd}");
    }
    let e = crate::device_unlock::pin_error(PinRefusal::Wrong { attempts_left: 2 });
    assert!(!format!("{e:?}").contains(PIN));
}

fn record_entry(store: &FakeStore) -> (String, Vec<u8>) {
    let entries = store.entries.lock().unwrap();
    let (label, bytes) = entries
        .iter()
        .find(|(l, _)| l.starts_with("dw-pinstate-"))
        .expect("an attempt record");
    (label.clone(), bytes.to_vec())
}

fn install_mark(demo: &Demo) -> Vec<u8> {
    std::fs::read(session_dir(demo).join("pin-install-mark")).expect("an install mark")
}

/// A same-device restore of a backup (docs/design/MOBILE-UNLOCK.md, "App PIN
/// items (iOS)" 7a): the record comes back as it was, the mark file does not.
#[test]
fn a_record_restored_without_its_install_mark_reads_as_tampering() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _, _) = pin_wallet(&store, &clock);
    let mark = install_mark(&demo);
    assert_eq!(mark.len(), MARK_LEN);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(session_dir(&demo).join("pin-install-mark"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
    let (label, backed_up) = record_entry(&store);
    assert_eq!(backed_up.len(), RECORD_LEN + MARK_LEN);
    assert_eq!(backed_up[RECORD_LEN..], mark[..]);
    for _ in 0..3 {
        assert_eq!(
            code(&unlock_pin(&demo, OTHER).unwrap_err()),
            "app.pin_wrong"
        );
    }
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");

    // With the mark kept, the old record would hand back three free tries.
    let restore = || {
        store
            .entries
            .lock()
            .unwrap()
            .insert(label.clone(), Zeroizing::new(backed_up.clone()));
        std::fs::remove_file(session_dir(&demo).join("pin-install-mark")).unwrap();
    };
    restore();
    let tampered = dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 3);
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pinWaitSecs"],
        tampered
    );
    let e = unlock_pin(&demo, PIN).unwrap_err();
    assert_eq!(code(&e), "app.pin_wait");
    // Bound to the new mark: the wait runs from the first read.
    let (_, now) = record_entry(&store);
    assert_eq!(now[RECORD_LEN..], install_mark(&demo)[..]);
    assert_ne!(install_mark(&demo), mark);
    clock.advance_secs(tampered);
    assert_eq!(
        unlock_pin(&demo, OTHER).unwrap_err()["data"]["attemptsLeft"],
        2
    );
    // Each restore again lands on the tampered record, never on a free try.
    restore();
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");
    clock.advance_secs(tampered);
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// A record written before the install mark keeps its count; the next
/// attempt writes it bound. A read alone writes nothing, so a status read
/// never races an attempt.
#[test]
fn a_record_from_before_the_install_mark_is_kept_and_bound() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _, _) = pin_wallet(&store, &clock);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_wrong"
    );
    let (label, stored) = record_entry(&store);
    store
        .entries
        .lock()
        .unwrap()
        .insert(label, Zeroizing::new(stored[..RECORD_LEN].to_vec()));
    std::fs::remove_file(session_dir(&demo).join("pin-install-mark")).unwrap();
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pinWaitSecs"],
        Value::Null
    );
    assert_eq!(record_entry(&store).1.len(), RECORD_LEN);
    assert_eq!(
        code(&unlock_pin(&demo, OTHER).unwrap_err()),
        "app.pin_wrong"
    );
    let (_, bound) = record_entry(&store);
    assert_eq!(bound[RECORD_LEN..], install_mark(&demo)[..]);
    assert_eq!(
        AttemptRecord::decode(&bound[..RECORD_LEN])
            .unwrap()
            .failures,
        2
    );
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// A damaged mark file is replaced, so the record reads as tampering.
#[test]
fn a_damaged_install_mark_reads_as_tampering() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _, _) = pin_wallet(&store, &clock);
    let path = session_dir(&demo).join("pin-install-mark");
    std::fs::write(&path, [9u8; MARK_LEN - 1]).unwrap();
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pinWaitSecs"],
        dw_vault::throttle_wait_secs(PIN_MAX_ATTEMPTS - 3)
    );
    assert_eq!(std::fs::read(&path).unwrap().len(), MARK_LEN);
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");
}

/// A mark that can't be read refuses the attempt, counts nothing and
/// replaces nothing.
#[test]
fn an_unreadable_install_mark_counts_nothing() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _, _) = pin_wallet(&store, &clock);
    let path = session_dir(&demo).join("pin-install-mark");
    let mark = std::fs::read(&path).unwrap();
    let (_, before) = record_entry(&store);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let e = unlock_pin(&demo, PIN).unwrap_err();
    assert!(
        !["app.pin_wrong", "app.pin_wait", "app.pin_destroyed"].contains(&code(&e)),
        "{e}"
    );
    assert_eq!(record_entry(&store).1, before);
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, &mark).unwrap();
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

fn session_dir(demo: &Demo) -> std::path::PathBuf {
    let state = demo.handle().state::<AppState>();
    tauri::async_runtime::block_on(state.session())
        .expect("session")
        .data_dir()
        .to_owned()
}

fn pin_entries(store: &FakeStore) -> Vec<String> {
    store
        .entries
        .lock()
        .unwrap()
        .keys()
        .filter(|l| l.starts_with("dw-pin") || l.starts_with("dw-biounlock-pin-"))
        .cloned()
        .collect()
}

#[test]
fn a_pin_that_is_not_six_digits_is_refused_uncounted() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    for bad in ["", "12345", "1234567", "12345a"] {
        assert_eq!(
            code(&unlock_pin(&demo, bad).unwrap_err()),
            "app.pin_rejected"
        );
    }
    for n in 1..=3u32 {
        let e = unlock_pin(&demo, OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
    }
    // Three counted, none for the malformed ones: the fourth waits.
    assert_eq!(code(&unlock_pin(&demo, PIN).unwrap_err()), "app.pin_wait");
}

/// "Set a PIN" on a passphrase wallet, stopped by a crash: before its seal
/// was written, and after it but before the vault's passphrase changed.
#[test]
fn set_a_pin_cut_short_leaves_a_passphrase_wallet() {
    for seal_written in [false, true] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = phone(&store, &clock);
        demo.ok("create_vault", json!({ "passphrase": "typed words" }));
        let state = demo.handle().state::<AppState>();
        let secret = DeviceSecret::generate().unwrap();
        let label = tauri::async_runtime::block_on(state.device.create_pin(
            &session_dir(&demo),
            None,
            None,
            &secret,
            PIN,
            PinMark::Superseding,
        ))
        .unwrap();
        if !seal_written {
            store.entries.lock().unwrap().remove(&label);
        }
        demo.ok("lock", json!({}));
        let status = demo.ok("device_unlock_status", json!({}));
        if seal_written {
            // Still read as a PIN wallet until a PIN shows the vault refuses
            // its secret: then the marked slot goes.
            assert_eq!(status["pin"], true, "{status}");
            demo.err(
                "unlock",
                json!({ "passphrase": "typed words" }),
                "app.pin_required",
            );
            assert_eq!(
                code(&unlock_pin(&demo, PIN).unwrap_err()),
                "app.device_unlock_not_protected"
            );
        } else {
            assert_eq!(
                (status["pin"].clone(), status["protected"].clone()),
                (json!(false), json!(false)),
                "{status}"
            );
        }
        assert_eq!(
            demo.ok("unlock", json!({ "passphrase": "typed words" }))["state"],
            "unlocked",
            "seal written: {seal_written}"
        );
        assert_eq!(demo.ok("device_unlock_status", json!({}))["pin"], false);
        // Its backups open with the typed passphrase: they go on.
        demo.ok("create_wallet", json!({ "wordCount": 12 }));
        crate::device_unlock_tests::wait_for_a_backup(&demo);
    }
}

#[test]
fn set_a_pin_with_a_wrong_passphrase_writes_nothing() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": "typed words" }));
    demo.err(
        "passphrase_to_pin",
        json!({ "passphrase": "other words", "newPin": PIN }),
        "vault.wrong_passphrase",
    );
    assert!(pin_entries(&store).is_empty(), "{:?}", pin_entries(&store));
    assert!(!session_dir(&demo).join("pin-unlock.json").exists());
}

/// The passphrase is checked before the PIN slot is written: a store that
/// would refuse the write is never asked, so a crash after a wrong
/// passphrase cannot leave a PIN slot behind.
#[test]
fn set_a_pin_checks_the_passphrase_before_writing() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": "typed words" }));
    store.set_unavailable(Some(DeviceUnavailableReason::NoHardware));
    demo.err(
        "passphrase_to_pin",
        json!({ "passphrase": "other words", "newPin": PIN }),
        "vault.wrong_passphrase",
    );
    demo.err(
        "passphrase_to_pin",
        json!({ "passphrase": "typed words", "newPin": PIN }),
        "app.pin_unavailable",
    );
}

#[test]
fn the_biometric_item_opens_nothing_once_the_pin_is_gone() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    demo.ok("lock", json!({}));
    // The seal alone goes (a destroy whose biometric removal failed).
    store
        .entries
        .lock()
        .unwrap()
        .retain(|l, _| !l.starts_with("dw-pin-"));
    demo.err(
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
        "app.pin_destroyed",
    );
    assert!(
        !pin_entries(&store)
            .iter()
            .any(|l| l.starts_with("dw-biounlock-pin-")),
        "{:?}",
        pin_entries(&store)
    );
}

#[test]
fn turning_biometric_unlock_off_removes_the_pin_wallets_item() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["biometricUnlock"],
        true
    );
    let status = demo.ok("remove_biometric_unlock", json!({}));
    assert_eq!(status["biometricUnlock"], false, "{status}");
    assert!(
        !pin_entries(&store)
            .iter()
            .any(|l| l.starts_with("dw-biounlock-pin-"))
    );
}

#[test]
fn a_device_secret_the_vault_refuses_is_not_sealed_under_a_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    // The vault's passphrase changed behind the device slot's back.
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let secret = store
        .entries
        .lock()
        .unwrap()
        .values()
        .next()
        .cloned()
        .unwrap();
    let old = Zeroizing::new(hex::encode(&*secret).into_bytes());
    tauri::async_runtime::block_on(
        session.change_passphrase(old, Zeroizing::new(b"elsewhere".to_vec())),
    )
    .unwrap();
    // Set aside, and the passphrase the vault takes is asked for instead.
    demo.err(
        "device_to_pin",
        json!({ "newPin": PIN, "prompt": prompt() }),
        "app.device_unlock_not_protected",
    );
    assert!(pin_entries(&store).is_empty(), "{:?}", pin_entries(&store));
}

/// A quiet grant (no credential) is the vault's policy alone: with "every
/// payment asks" on, a PIN wallet just unlocked by its PIN still refuses
/// one, so nothing of the PIN is kept between calls; only the PIN itself
/// (or the biometric item) grants the payment.
#[test]
fn a_quiet_grant_follows_the_vault_policy_and_no_pin_is_kept() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    let spend = json!({ "kind": "spend", "maxDuffs": 1000 });
    let pin = json!({ "kind": "pin", "pin": PIN });
    let change = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "changeCredential" }, "walletId": null, "credential": pin }),
    );
    demo.ok(
        "set_payment_authentication",
        json!({ "on": true, "grantId": change["id"] }),
    );
    demo.err(
        "authorize",
        json!({ "purpose": spend, "walletId": wallet, "credential": { "kind": "unencrypted" } }),
        "vault.credential_required",
    );
    unlock_pin(&demo, PIN).unwrap();
    demo.err(
        "authorize",
        json!({ "purpose": spend, "walletId": wallet, "credential": { "kind": "unencrypted" } }),
        "vault.credential_required",
    );
    demo.ok(
        "authorize",
        json!({ "purpose": spend, "walletId": wallet, "credential": pin }),
    );
}

/// U3 (a): a PIN unlock opens the payment allowance exactly as a typed passphrase does, and a
/// payment over the limit approved with the PIN leaves it as it was (still open, the same total
/// left): only an unlock opens or renews it.
#[test]
fn a_pin_unlock_opens_the_allowance_and_an_approval_over_it_leaves_it_as_it_was() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    demo.ok("lock", json!({}));
    unlock_pin(&demo, PIN).unwrap();
    let spend = |duffs: u64, credential: Value| json!({ "purpose": { "kind": "spend", "maxDuffs": duffs }, "walletId": wallet, "credential": credential });
    demo.ok("authorize", spend(1_000, json!({ "kind": "unencrypted" })));
    let left = demo.ok("quick_unlock_policy", json!({}))["signingWindowRemainingDuffs"].clone();
    assert!(left.as_u64().is_some(), "{left}");
    demo.ok(
        "authorize",
        spend(200_000_000, json!({ "kind": "pin", "pin": PIN })),
    );
    let after = demo.ok("quick_unlock_policy", json!({}));
    assert_eq!(after["signingWindowOpen"], true);
    assert_eq!(after["signingWindowRemainingDuffs"], left);
    demo.ok("authorize", spend(1_000, json!({ "kind": "unencrypted" })));
}

/// A launch of a PIN wallet on a phone whose store would hold a probe that never returns (a wedged
/// secure store, every call on one worker as Android's and iOS's are): the lock screen's status
/// answers with the pad's data, no call waits on the store's worker, no probe is written, and the
/// PIN opens the wallet.
#[test]
fn a_pin_wallets_launch_never_waits_on_a_probe() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    demo.handle()
        .state::<AppState>()
        .device
        .install(Arc::clone(&store) as Arc<dyn crate::device_unlock::DeviceSecretStore>);
    let held = store.hold_probes();
    let probes = store.probe_count();
    let status = promptly(&demo, &held, "device_unlock_status", json!({})).unwrap();
    assert_eq!(
        (&status["pin"], &status["keyLost"]),
        (&json!(true), &json!(false)),
        "{status}"
    );
    let unlocked = promptly(&demo, &held, "unlock_with_pin", by_pin(PIN)).expect("unlocked");
    assert_eq!(unlocked["state"], "unlocked", "{unlocked}");
    assert_eq!(
        store.main_slow_waits(),
        0,
        "a call waited on the store's worker"
    );
    assert_eq!(store.probe_count(), probes, "a launch writes no probe");
}

/// Forgot on a PIN wallet's lock screen starts a probe that never returns. While it is still held,
/// the pad's status, a wrong and a right PIN and the PIN's biometric prompt all complete, none of
/// them waiting on the store's worker, and Forgot's request keeps answering "unknown" (its screen
/// then falls back to a passphrase), with no second probe.
#[test]
fn a_wedged_probe_from_forgot_holds_up_no_pin_attempt_or_prompt() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).expect("unlocked");
    let status = demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    assert_eq!(status["biometricUnlock"], true, "{status}");
    demo.ok("lock", json!({}));
    demo.handle()
        .state::<AppState>()
        .device
        .install(Arc::clone(&store) as Arc<dyn crate::device_unlock::DeviceSecretStore>);
    let held = store.hold_probes();
    let probes = store.probe_count();
    let answer = promptly(&demo, &held, "device_unlock_pin_probe", json!({})).unwrap();
    assert_eq!(answer["pinUnknown"], true, "{answer}");
    eventually(|| store.probe_held());
    let still_held = |what: &str| assert!(store.probe_held(), "the probe was released by {what}");
    let status = promptly(&demo, &held, "device_unlock_status", json!({})).unwrap();
    assert_eq!(
        (&status["pin"], &status["biometricUnlock"]),
        (&json!(true), &json!(true)),
        "{status}"
    );
    still_held("the status");
    let wrong = if PIN == "000000" { "111111" } else { "000000" };
    promptly(&demo, &held, "unlock_with_pin", by_pin(wrong)).expect_err("a wrong PIN");
    still_held("a wrong PIN");
    let unlocked = promptly(
        &demo,
        &held,
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
    )
    .unwrap();
    assert_eq!(unlocked["state"], "unlocked", "{unlocked}");
    still_held("the biometric prompt");
    demo.ok("lock", json!({}));
    let unlocked = promptly(&demo, &held, "unlock_with_pin", by_pin(PIN)).expect("unlocked");
    assert_eq!(unlocked["state"], "unlocked", "{unlocked}");
    still_held("the PIN");
    let answer = promptly(&demo, &held, "device_unlock_pin_probe", json!({})).unwrap();
    assert_eq!(answer["pinUnknown"], true, "{answer}");
    still_held("the second request");
    assert_eq!(
        store.main_slow_waits(),
        0,
        "a call waited on the store's worker"
    );
    assert_eq!(store.probe_count(), probes + 1, "one probe");
}

/// `pin_to_passphrase` refuses a credential marker as the new passphrase before the PIN is tried:
/// a wrong PIN beside it counts nothing.
#[test]
fn pin_to_passphrase_refuses_a_credential_marker_before_the_pin_counts() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).expect("unlocked");
    let wrong = if PIN == "000000" { "111111" } else { "000000" };
    for pin in [PIN, wrong] {
        demo.err(
            "pin_to_passphrase",
            json!({ "pin": pin, "newPassphrase": "\u{0}dw:device-lock" }),
            "invalid_argument",
        );
    }
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["pinAttemptsLeft"]),
        (&json!(true), &Value::Null),
        "{status}"
    );
}

#[test]
fn pin_to_passphrase_refuses_unfinished_recovery_before_pin_attempt() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).expect("unlocked");
    let path = session_dir(&demo).join("pin-unlock.json");
    let current: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let pending = json!({
        "version": 1,
        "slot": "dw-pin-22222222222222222222222222222222",
        "vaultId": null,
        "previous": { "slot": current["slot"], "vaultId": current["vaultId"] },
        "replaces": current["vaultId"],
    });
    std::fs::write(&path, serde_json::to_string_pretty(&pending).unwrap()).unwrap();
    let wrong = if PIN == "000000" { "111111" } else { "000000" };
    demo.err(
        "authorize",
        json!({
            "purpose": { "kind": "changeCredential" },
            "walletId": null,
            "credential": { "kind": "pin", "pin": wrong, "forPassphrase": true },
        }),
        "app.device_unlock_recovery_unfinished",
    );
    demo.err(
        "pin_to_passphrase",
        json!({ "pin": wrong, "newPassphrase": "stronger" }),
        "app.device_unlock_recovery_unfinished",
    );
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["pinAttemptsLeft"]),
        (&json!(true), &Value::Null),
        "{status}"
    );
}

/// Wrong PINs one short of the last, with the wallet open, and the next one's wait over.
fn nine_wrong(demo: &Demo, clock: &FakeClock, wallet: &str) {
    for n in 1..PIN_MAX_ATTEMPTS {
        clock.advance_secs(10 * 86_400 * 40);
        let e = reveal_grant(demo.caller(), wallet, OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "attempt {n}: {e}");
    }
    clock.advance_secs(10 * 86_400 * 40);
}

/// A PIN attempt that takes no other command's lock: a grant's.
fn reveal_grant(
    call: impl Fn(&str, Value) -> Result<Value, Value>,
    wallet: &str,
    pin: &str,
) -> Result<Value, Value> {
    call(
        "authorize",
        json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "pin", "pin": pin } }),
    )
}

/// The tenth wrong PIN waits behind a system prompt while a wallet nobody backed up is added: it
/// goes by the wallets there when its turn comes, so the key stays. The new wallet does not wait
/// for the prompt.
#[test]
fn a_last_wrong_pin_that_waited_keeps_the_key_of_a_wallet_added_meanwhile() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    nine_wrong(&demo, &clock, &wallet);
    let prompts = store.prompt_count();
    let open = store.hold_prompt();
    let call = demo.caller();
    std::thread::scope(|s| {
        let prompted = s.spawn(|| {
            call(
                "authorize",
                json!({ "purpose": { "kind": "spend", "maxDuffs": 1 }, "walletId": wallet, "credential": { "kind": "biometric", "prompt": prompt() } }),
            )
        });
        eventually(|| store.prompt_count() > prompts);
        let last = s.spawn(|| reveal_grant(call, &wallet, OTHER));
        // Long enough for an attempt that does not wait to read its limit.
        std::thread::sleep(Duration::from_millis(500));
        promptly(&demo, &open, "create_wallet", json!({ "wordCount": 12 })).unwrap();
        assert!(!last.is_finished(), "the attempt waits for the prompt");
        drop(open);
        prompted.join().unwrap().unwrap();
        let e = last.join().unwrap().unwrap_err();
        assert_eq!(code(&e), "app.pin_wrong", "{e}");
        assert_eq!(e["data"]["attemptsLeft"], Value::Null, "{e}");
    });
    assert!(has_biometric_item(&store));
    demo.ok("lock", json!({}));
    clock.advance_secs(10 * 86_400 * 40);
    assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
}

/// A wallet is being added when the last wrong PIN comes: the attempt waits until its keys are in
/// the vault, not only until the add began, and so keeps the key.
#[test]
fn a_last_wrong_pin_waits_for_a_wallet_being_added() {
    let options = json!({ "birthHeight": 0 });
    for command in ["create_wallet", "import_wallet", "import_key_material"] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, _) = pin_wallet(&store, &clock);
        unlock_pin(&demo, PIN).unwrap();
        nine_wrong(&demo, &clock, &wallet);
        let args = match command {
            "create_wallet" => json!({ "wordCount": 12 }),
            "import_wallet" => {
                let phrase = demo.ok(
                    "generate_mnemonic",
                    json!({ "wordCount": 12, "language": "english" }),
                );
                json!({ "mnemonic": phrase, "bip39Passphrase": null, "options": options })
            }
            _ => {
                json!({ "material": { "kind": "hdSeed", "seedHex": "11".repeat(64) }, "options": options })
            }
        };
        let state = demo.handle().state::<AppState>();
        let session = tauri::async_runtime::block_on(state.session()).unwrap();
        let held = tauri::async_runtime::block_on(session.hold_wallet_adds_for_test());
        let call = demo.caller();
        std::thread::scope(|s| {
            let added = s.spawn(move || call(command, args));
            eventually(|| state.device.pin_limit_held() || added.is_finished());
            let last = s.spawn(|| reveal_grant(call, &wallet, OTHER));
            std::thread::sleep(Duration::from_secs(1));
            let early = (added.is_finished(), last.is_finished());
            drop(held);
            assert_eq!(early, (false, false), "{command}: (added, attempted)");
            added.join().unwrap().unwrap();
            let e = last.join().unwrap().unwrap_err();
            assert_eq!(code(&e), "app.pin_wrong", "{command}: {e}");
        });
        demo.ok("lock", json!({}));
        clock.advance_secs(10 * 86_400 * 40);
        assert_eq!(unlock_pin(&demo, PIN).unwrap()["state"], "unlocked");
    }
}

/// A biometric approval that waited goes by the PIN in force when the wait ends: one set meanwhile
/// is not mistaken for a destroyed one, which would take the biometric item with it.
#[test]
fn a_biometric_approval_that_waited_goes_by_a_pin_set_meanwhile() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let limit = tauri::async_runtime::block_on(state.device.pin_limit());
    let call = demo.caller();
    std::thread::scope(|s| {
        let approval = s.spawn(|| {
            call(
                "authorize",
                json!({ "purpose": { "kind": "spend", "maxDuffs": 1 }, "walletId": wallet, "credential": { "kind": "biometric", "prompt": prompt() } }),
            )
        });
        std::thread::sleep(Duration::from_millis(500));
        // Under the limit only because the approval holds no prompt: the order is the other one.
        tauri::async_runtime::block_on(async {
            let (dir, id) = (session.data_dir(), session.vault().vault_id());
            let old = state.device.pin_slot(dir, id.clone()).await.unwrap();
            let label = state
                .device
                .create_pin(dir, old, None, &secret(), NEW_PIN, PinMark::Unmarked)
                .await
                .unwrap();
            let kind = crate::device_unlock::SlotKind::Pin;
            assert!(state.device.commit(dir, kind, label, id.unwrap()).await);
        });
        drop(limit);
        approval.join().unwrap().unwrap();
    });
    assert!(has_biometric_item(&store));
}

/// The phone lost the PIN's key while the wallet is open. With no biometric nothing opens the vault
/// after its next lock, so no wallet is added on any path; a biometric that works can still set a
/// new PIN, so one is. Nothing is deleted, and no attempt is counted.
#[test]
fn no_wallet_is_added_once_the_phone_lost_the_pins_key_unless_a_biometric_opens_it() {
    for (biometric, gone) in [
        (None, false),
        (None, true),
        (Some(true), false),
        (Some(false), false),
    ] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        // A seal that is gone is a lost key only while a phrase was never backed up.
        let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, !gone);
        unlock_pin(&demo, PIN).unwrap();
        if biometric.is_some() {
            demo.ok(
                "set_pin_biometric",
                json!({ "pin": PIN, "on": true, "prompt": prompt() }),
            );
        }
        let find = |prefix: &str| {
            pin_entries(&store)
                .into_iter()
                .find(|l| l.starts_with(prefix))
        };
        let seal = find("dw-pin-").unwrap();
        if gone {
            store.entries.lock().unwrap().remove(&seal);
        } else {
            store.invalidated.lock().unwrap().push(seal);
        }
        if biometric == Some(false) {
            store.enroll_new_biometric();
        }
        // Backed up: the phrase is the way back. Never backed up: a new PIN, set now.
        let refusal = if gone {
            "app.new_pin_needed"
        } else {
            "app.restore_needed"
        };
        let before = pin_entries(&store);
        if biometric == Some(true) {
            demo.ok("create_wallet", json!({ "wordCount": 12 }));
            continue;
        }
        demo.err("create_wallet", json!({ "wordCount": 12 }), refusal);
        for (command, args) in other_ways_in(&demo) {
            demo.err(command, args, refusal);
        }
        assert_eq!(pin_entries(&store), before);
        let facts = demo.ok("phrase_backups", json!({}));
        assert_eq!(facts.as_array().unwrap().len(), 1, "{facts}");
        assert_eq!(facts[0]["walletId"], json!(wallet), "{facts}");
    }
}

/// An open PIN wallet whose phrase counts as `backed_up`, and whose PIN's key the phone then lost.
fn open_with_a_lost_key(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
    backed_up: bool,
) -> (Demo, String, String) {
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(store, clock, backed_up);
    unlock_pin(&demo, PIN).unwrap();
    lose_pin_key(store);
    (demo, wallet, mnemonic)
}

fn lose_pin_key(store: &FakeStore) {
    let seal = (pin_entries(store).into_iter())
        .find(|l| l.starts_with("dw-pin-"))
        .unwrap();
    store.invalidated.lock().unwrap().push(seal);
}

fn replace_pin(
    call: impl Fn(&str, Value) -> Result<Value, Value>,
    pin: &str,
) -> Result<Value, Value> {
    call(
        "replace_lost_pin",
        json!({ "newPin": pin, "prompt": prompt() }),
    )
}

/// The making-over of older backups runs while a lost PIN is replaced, on a
/// wallet whose vault file an earlier version wrote: the backup from before
/// the PIN keeps every byte.
#[test]
fn making_backups_over_while_a_lost_pin_is_replaced_touches_none() {
    const FIRST: &str = "correct horse battery";
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": FIRST }));
    let created = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    crate::device_unlock_tests::wait_for_a_backup(&demo);
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": FIRST, "newPin": PIN }),
    );
    let listed = demo.ok("automatic_backups", json!({ "walletId": null }));
    let made: std::path::PathBuf = listed[0]["path"].as_str().unwrap().into();
    let wallet = created["walletId"].as_str().unwrap();
    let old = made.with_file_name(format!("{wallet}.2020-01-01-00-00.dwbackup"));
    std::fs::rename(&made, &old).unwrap();
    let bytes = std::fs::read(&old).unwrap();
    let vault = {
        let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
        session.vault().dir().join("vault.dwv")
    };
    demo.ok("close_network", json!({}));
    let mut file: Value = serde_json::from_slice(&std::fs::read(&vault).unwrap()).unwrap();
    let slot = file["slot_p"].as_object_mut().unwrap();
    assert_eq!(slot.remove("copies_follow"), Some(json!(false)));
    std::fs::write(&vault, serde_json::to_vec(&file).unwrap()).unwrap();
    demo.open();
    unlock_pin(&demo, PIN).unwrap();
    lose_pin_key(&store);
    assert!(new_pin_due(&demo));
    let session = tauri::async_runtime::block_on(demo.state().session()).unwrap();
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hook = Arc::clone(&ran);
    *store.after_bound_write.lock().unwrap() = Some((
        1,
        Box::new(move || {
            session.back_up_after_credential_change();
            // Time for a run that should not happen.
            std::thread::sleep(Duration::from_secs(3));
            hook.store(true, std::sync::atomic::Ordering::SeqCst);
        }),
    ));
    replace_pin(demo.caller(), NEW_PIN).unwrap();
    assert!(ran.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(crate::device_unlock_tests::backups(&demo), 1, "no new one");
    assert_eq!(std::fs::read(&old).unwrap(), bytes);
    assert!(restores_with(&old, FIRST));
}

fn new_pin_due(demo: &Demo) -> bool {
    demo.ok("device_unlock_status", json!({}))["newPinDue"] == json!(true)
}

/// Never backed up, and the key is lost while the wallet is open: a new PIN is set behind the
/// phone's own lock, the wallet opens with it after the next lock, holds the same phrase, and takes
/// new wallets again. Nothing of the lost PIN is left.
#[test]
fn a_lost_pin_key_gives_way_to_a_new_pin_while_the_wallet_is_open() {
    for with_dead_biometric in [false, true] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
        demo.behind_lock_gate();
        unlock_pin(&demo, PIN).unwrap();
        assert!(!new_pin_due(&demo), "the PIN works");
        if with_dead_biometric {
            demo.ok(
                "set_pin_biometric",
                json!({ "pin": PIN, "on": true, "prompt": prompt() }),
            );
        }
        lose_pin_key(&store);
        if with_dead_biometric {
            assert!(!new_pin_due(&demo), "the biometric works");
            store.enroll_new_biometric();
        }
        let old = pin_entries(&store);
        assert!(new_pin_due(&demo));
        let prompts = store.prompt_count();
        let status = replace_pin(demo.caller(), SHORT).unwrap();
        assert_eq!(store.prompt_count(), prompts + 1, "the phone's lock, once");
        assert_eq!(
            (&status["pin"], &status["keyLost"], &status["pinLength"]),
            (&json!(true), &json!(false), &json!(4)),
            "{status}"
        );
        assert!(!new_pin_due(&demo));
        let kept = pin_entries(&store);
        assert!(old.iter().all(|l| !kept.contains(l)), "{old:?} {kept:?}");
        assert_eq!(
            store.entries.lock().unwrap().len(),
            2,
            "a seal and its record"
        );
        demo.ok("create_wallet", json!({ "wordCount": 12 }));
        demo.ok("lock", json!({}));
        // Also in the next run of the app, which reads the index and the vault from disk.
        demo.ok("close_network", json!({}));
        demo.open();
        assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
        let grant = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "pin", "pin": SHORT } }),
        );
        let revealed = demo.ok(
            "reveal_mnemonic",
            json!({ "walletId": wallet, "grantId": grant["id"] }),
        );
        assert!(
            revealed.to_string().contains(&mnemonic),
            "the wallet's own phrase"
        );
    }
}

/// A phone without a lock has nothing to ask; one whose store can't ask is no yes.
#[test]
fn a_new_pin_asks_the_phones_lock_only_where_there_is_one() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let prompts = store.prompt_count();
    for reason in [
        DeviceUnavailableReason::OsTooOld,
        DeviceUnavailableReason::NoHardware,
    ] {
        store.set_unavailable(Some(reason));
        assert!(!new_pin_due(&demo), "{reason:?}");
        let e = replace_pin(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "{reason:?}");
    }
    store.set_unavailable(Some(DeviceUnavailableReason::NoSecureLockScreen));
    assert!(new_pin_due(&demo));
    replace_pin(demo.caller(), SHORT).unwrap();
    assert_eq!(store.prompt_count(), prompts);
}

/// Everything that keeps an open app from being enough. Each refusal changes nothing: the store's
/// entries, the index and the vault are as they were.
#[test]
fn a_new_pin_is_refused_wherever_an_open_app_is_not_enough() {
    let refused = |demo: &Demo, store: &FakeStore, why: &str| {
        let index = || std::fs::read(session_dir(demo).join("pin-unlock.json")).ok();
        let vault = || std::fs::read(session_dir(demo).join("vault").join("vault.dwv")).ok();
        let before = (pin_entries(store).len(), index(), vault());
        assert!(before.1.is_some() && before.2.is_some(), "the files' names");
        let prompts = store.prompt_count();
        assert!(!new_pin_due(demo), "{why}");
        let e = replace_pin(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), why, "{e}");
        assert_eq!(store.prompt_count(), prompts, "nothing asked: {why}");
        assert_eq!((pin_entries(store).len(), index(), vault()), before);
    };
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    // The PIN works.
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    refused(&demo, &store, "app.pin_required");
    // Its tries were used up while the wallet was open.
    nine_wrong(&demo, &clock, &wallet);
    let e = reveal_grant(demo.caller(), &wallet, OTHER).unwrap_err();
    assert_eq!(code(&e), "app.pin_destroyed");
    refused(&demo, &store, "app.restore_needed");
    // Not even once the backup record is damaged or gone and the phrase reads as never backed up.
    std::fs::write(backup_record(&demo), "{").unwrap();
    refused(&demo, &store, "app.restore_needed");
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    assert_eq!(
        demo.ok("phrase_backups", json!({}))[0]["state"],
        json!("pending")
    );
    refused(&demo, &store, "app.restore_needed");

    // Every phrase is backed up: the phrase is the way back.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, true);
    refused(&demo, &store, "app.restore_needed");
    // A record that can't be read says nothing.
    std::fs::write(backup_record(&demo), "{").unwrap();
    refused(&demo, &store, "app.restore_needed");

    // Locked: the vault holds no key to keep.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    demo.behind_lock_gate();
    demo.ok("lock", json!({}));
    refused(&demo, &store, "app.restore_needed");
}

/// Every phrase is backed up, and the open app adds a wallet nobody backs up: before the key is lost,
/// or after it while a biometric still works. That wallet makes no new PIN due for the others, until
/// the PIN itself opened the wallet again.
#[test]
fn a_wallet_the_open_app_adds_makes_no_new_pin_due() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    lose_pin_key(&store);
    assert!(!new_pin_due(&demo));
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.restore_needed", "{e}");
    // The PIN given since: the owner's own two wallets, one of them never backed up.
    store.invalidated.lock().unwrap().clear();
    demo.ok("lock", json!({}));
    unlock_pin(&demo, PIN).unwrap();
    lose_pin_key(&store);
    assert!(new_pin_due(&demo));

    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    lose_pin_key(&store);
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    // Nor after the next start, opened by the biometric.
    demo.ok("close_network", json!({}));
    demo.open();
    demo.ok(
        "unlock_with_biometrics",
        json!({ "mixingOnly": false, "prompt": prompt() }),
    );
    store.enroll_new_biometric();
    assert!(!new_pin_due(&demo));
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.restore_needed", "{e}");
}

/// A damaged backup record is set aside at the next save, and every wallet then reads as never backed
/// up: that makes no new PIN due until the PIN itself was given. Nor does a wallet added while the
/// record can't be read.
#[test]
fn a_damaged_backup_record_makes_no_new_pin_due() {
    for added in [false, true] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, ..) = pin_wallet(&store, &clock);
        unlock_pin(&demo, PIN).unwrap();
        std::fs::write(backup_record(&demo), "{").unwrap();
        if added {
            demo.ok("create_wallet", json!({ "wordCount": 12 }));
        } else {
            demo.ok("adopt_phrase_backups", json!({ "later": [] }));
        }
        lose_pin_key(&store);
        assert!(!new_pin_due(&demo), "added: {added}");
        let e = replace_pin(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "added: {added}: {e}");
        store.invalidated.lock().unwrap().clear();
        demo.ok("lock", json!({}));
        unlock_pin(&demo, PIN).unwrap();
        lose_pin_key(&store);
        assert!(new_pin_due(&demo), "added: {added}");
    }
}

/// Every write of the vault says it failed, though each landed: the new PIN is in force at once, a
/// wrong one counted after it changes nothing of that, and it opens the wallet from disk too.
#[test]
fn a_new_pin_whose_vault_write_landed_is_in_force_whatever_the_write_said() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
    for _ in 0..3 {
        dw_vault::fault::arm(&vault, dw_vault::fault::Fault::DirSync);
    }
    replace_pin(demo.caller(), SHORT).unwrap();
    assert!(!new_pin_due(&demo));
    demo.ok("lock", json!({}));
    assert_eq!(
        code(&unlock_pin(&demo, SHORT_OTHER).unwrap_err()),
        "app.pin_wrong"
    );
    assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
}

/// Once such a new PIN is in force, another one is not due, and the one that replaces it goes by it, also
/// with a full disk: after a restart the wallet opens with the PIN the user was told of last.
#[test]
fn a_new_pin_in_place_stays_valid_whatever_comes_after_it() {
    for changed in [false, true] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
        let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
        for _ in 0..3 {
            dw_vault::fault::arm(&vault, dw_vault::fault::Fault::DirSync);
        }
        replace_pin(demo.caller(), SHORT).unwrap();
        std::fs::create_dir(vault.join("vault.dwv.tmp")).unwrap();
        let e = replace_pin(demo.caller(), SHORT_OTHER).unwrap_err();
        assert_eq!(code(&e), "app.pin_required", "{e}");
        if changed {
            demo.ok(
                "change_pin",
                json!({ "oldPin": SHORT, "newPin": SHORT_OTHER }),
            );
        }
        demo.ok("close_network", json!({}));
        demo.open();
        let pin = if changed { SHORT_OTHER } else { SHORT };
        let status = unlock_pin(&demo, pin).unwrap();
        assert_eq!(status["state"], "unlocked");
        assert_eq!(status["walletsWithSecrets"], json!([wallet]));
    }
}

/// The vault can't be written at all (a full disk): the wallet stays open, a new PIN stays due, no
/// wallet is added, and the PIN that did not make it is not tried on the vault. Nothing sends the user
/// to a restart, which would drop the only key; the next try makes it good.
#[test]
fn a_new_pin_whose_vault_write_failed_stays_due_and_the_next_one_makes_it_good() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
    let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
    let blocker = vault.join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    for _ in 0..2 {
        let e = replace_pin(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), "app.new_pin_unsaved", "{e}");
        assert!(new_pin_due(&demo));
    }
    demo.err(
        "create_wallet",
        json!({ "wordCount": 12 }),
        "app.new_pin_needed",
    );
    let file = vault.join("vault.dwv");
    let before = std::fs::read(&file).unwrap();
    let pin = json!({ "kind": "pin", "pin": SHORT });
    let spend = json!({ "kind": "spend", "maxDuffs": 1000 });
    for (command, args) in [
        (
            "unlock_with_pin",
            json!({ "pin": SHORT, "mixingOnly": false }),
        ),
        (
            "authorize",
            json!({ "purpose": spend, "walletId": wallet, "credential": pin }),
        ),
        ("change_pin", json!({ "oldPin": SHORT, "newPin": OTHER })),
        (
            "pin_to_passphrase",
            json!({ "pin": SHORT, "newPassphrase": "a long new passphrase" }),
        ),
    ] {
        demo.err(command, args, "app.new_pin_unsaved");
        assert_eq!(
            demo.ok("lock_status", json!({}))["state"],
            "unlocked",
            "{command}"
        );
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_dir(&blocker).unwrap();
    replace_pin(demo.caller(), NEW_PIN).unwrap();
    assert!(!new_pin_due(&demo));
    assert_eq!(pin_entries(&store).len(), 2, "a seal and its record");
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(unlock_pin(&demo, NEW_PIN).unwrap()["state"], "unlocked");
}

/// The same, and then the store loses the entry made for that new PIN too: a new PIN stays due, nothing
/// sends the user to a restart, and the next try makes it good.
#[test]
fn a_new_pin_stays_due_when_the_entry_of_a_failed_one_is_lost_too() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let blocker = session_dir(&demo)
        .join(dw_vault::VAULT_DIR)
        .join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.new_pin_unsaved", "{e}");
    let seals = pin_entries(&store);
    (store.invalidated.lock().unwrap())
        .extend(seals.into_iter().filter(|l| l.starts_with("dw-pin-")));
    assert!(new_pin_due(&demo));
    demo.err(
        "pin_to_passphrase",
        json!({ "pin": SHORT, "newPassphrase": "a long new passphrase" }),
        "app.new_pin_unsaved",
    );
    std::fs::remove_dir(&blocker).unwrap();
    replace_pin(demo.caller(), NEW_PIN).unwrap();
    assert!(!new_pin_due(&demo));
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(unlock_pin(&demo, NEW_PIN).unwrap()["state"], "unlocked");
}

/// Once a new PIN is in force, the failed one before it counts no more: a passphrase wallet whose later
/// vault write fails is offered no new PIN.
#[test]
fn a_failed_new_pin_is_forgotten_once_the_next_one_is_in_force() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let blocker = session_dir(&demo)
        .join(dw_vault::VAULT_DIR)
        .join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap_err();
    std::fs::remove_dir(&blocker).unwrap();
    replace_pin(demo.caller(), NEW_PIN).unwrap();
    demo.ok(
        "pin_to_passphrase",
        json!({ "pin": NEW_PIN, "newPassphrase": "a long new passphrase" }),
    );
    let state = demo.handle().state::<AppState>();
    let session = state.session_for_lock().expect("a session");
    state.device.hold_unsettled(&session);
    assert!(!new_pin_due(&demo));
}

/// A restore to a passphrase takes the place of the vault whose new PIN failed: its wallet is not taken
/// for lost, and wallets can be added at once.
#[test]
fn a_failed_new_pin_is_forgotten_once_a_restore_replaced_its_vault() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = open_with_a_lost_key(&store, &clock, false);
    let blocker = session_dir(&demo)
        .join(dw_vault::VAULT_DIR)
        .join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap_err();
    std::fs::remove_dir(&blocker).unwrap();
    demo.ok("lock", json!({}));
    demo.ok(
        "recover_with_mnemonic",
        json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "newPassphrase": "a long new passphrase" }),
    );
    assert!(!new_pin_due(&demo));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
}

/// Locked with the new PIN unsaved, the app has no key left to lose: a new session reads what the disk
/// holds, and that is what a restart is for.
#[test]
fn a_restart_is_asked_for_only_once_no_key_is_left_to_lose() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let blocker = session_dir(&demo)
        .join(dw_vault::VAULT_DIR)
        .join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap_err();
    let open = unlock_pin(&demo, SHORT).unwrap_err();
    assert_eq!(code(&open), "app.new_pin_unsaved", "{open}");
    demo.ok("lock", json!({}));
    let locked = unlock_pin(&demo, SHORT).unwrap_err();
    assert_eq!(code(&locked), "app.device_unlock_restart", "{locked}");
}

/// While a lost PIN is replaced, the index names the new slot before it has a seal: the wallet still
/// takes no automatic backup. Once it opens with a passphrase, it does.
#[test]
fn a_wallet_whose_lost_pin_is_being_replaced_takes_no_automatic_backup() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    let id = session.vault().vault_id().unwrap();
    let bound = state.device.bound(session.data_dir().to_owned());
    assert!(bound(&id));
    let during = Arc::new(Mutex::new(None));
    let (asked, answer, vault) = (Arc::clone(&bound), Arc::clone(&during), id.clone());
    *store.after_bound_write.lock().unwrap() = Some((
        1,
        Box::new(move || *answer.lock().unwrap() = Some(asked(&vault))),
    ));
    replace_pin(demo.caller(), NEW_PIN).unwrap();
    assert_eq!(*during.lock().unwrap(), Some(true));
    assert!(bound(&id));
    demo.ok(
        "pin_to_passphrase",
        json!({ "pin": NEW_PIN, "newPassphrase": "correct horse battery" }),
    );
    assert!(!bound(&id));
}

/// The new PIN's entry reads back wrong: the vault keeps its old secret, and the PIN stays due.
#[test]
fn a_new_pin_that_does_not_read_back_changes_nothing() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let file = session_dir(&demo).join("vault").join("vault.dwv");
    let before = (std::fs::read(&file).unwrap(), pin_entries(&store).len());
    let spoiled = Arc::clone(&store);
    *store.after_bound_write.lock().unwrap() = Some((
        2,
        Box::new(move || {
            let mut entries = spoiled.entries.lock().unwrap();
            let lost = spoiled.invalidated.lock().unwrap().clone();
            for (label, bytes) in entries.iter_mut() {
                if label.starts_with("dw-pin-") && !lost.contains(label) {
                    *bytes.last_mut().unwrap() ^= 1;
                }
            }
        }),
    ));
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.new_pin_unsaved", "{e}");
    assert_eq!(
        (std::fs::read(&file).unwrap(), pin_entries(&store).len()),
        before
    );
    assert!(new_pin_due(&demo));
}

/// The phone's store keeps nothing (a full disk): the same answer, and nothing changed.
#[test]
fn a_new_pin_whose_entry_the_store_does_not_keep_says_it_was_not_saved() {
    for entry in ["dw-pin-", "dw-pinstate-"] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
        let before = pin_entries(&store).len();
        (store.bound_write_failures.lock().unwrap()).push_back((
            entry.into(),
            DeviceStoreError::Failed("no space left".into()),
        ));
        let e = replace_pin(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), "app.new_pin_unsaved", "{entry}: {e}");
        assert_eq!(pin_entries(&store).len(), before, "{entry}");
        assert!(new_pin_due(&demo), "{entry}");
        replace_pin(demo.caller(), SHORT).unwrap();
        assert!(!new_pin_due(&demo), "{entry}");
    }
}

/// Runs once the new slot has taken the index, at this device-bound write from now: no index is written
/// any more, as on a full disk.
fn no_index_is_written_from(demo: &Demo, store: &FakeStore, write: usize) -> std::path::PathBuf {
    let blocker = session_dir(demo).join("pin-unlock.json.tmp");
    let made = blocker.clone();
    *store.after_bound_write.lock().unwrap() =
        Some((write, Box::new(move || std::fs::create_dir(&made).unwrap())));
    blocker
}

/// The new PIN could not be kept, and the index it had replaced can't be written back either: the open
/// wallet still says that a new PIN is due, still shows its phrase, and takes no backup that only the
/// lost PIN would open. The next try makes it good.
#[test]
fn a_new_pin_whose_way_back_fails_too_stays_due() {
    let no_space = || DeviceStoreError::Failed("no space left".into());
    for stage in ["store", "read back"] {
        for phrase_first in [false, true] {
            let why = format!("{stage}, phrase first: {phrase_first}");
            let (store, clock) = (FakeStore::new(), FakeClock::new());
            let (demo, wallet, mnemonic) = open_with_a_lost_key(&store, &clock, false);
            let state = demo.handle().state::<AppState>();
            let session = tauri::async_runtime::block_on(state.session()).unwrap();
            let bound = state.device.bound(session.data_dir().to_owned());
            let id = session.vault().vault_id().unwrap();
            // The attempt record is written first, then the seal.
            let blocker = no_index_is_written_from(&demo, &store, 1);
            let failures = match stage {
                "store" => &store.bound_write_failures,
                _ => &store.bound_failures,
            };
            (failures.lock().unwrap()).push_back(("dw-pin-".into(), no_space()));
            let e = replace_pin(demo.caller(), SHORT).unwrap_err();
            assert_eq!(code(&e), "app.new_pin_unsaved", "{why}: {e}");
            assert!(
                !session_dir(&demo).join("pin-unlock.json").exists(),
                "{why}"
            );
            assert!(new_pin_due(&demo), "{why}");
            assert!(bound(&id), "{why}");
            demo.err(
                "backup_wallet",
                json!({ "walletId": wallet, "fileName": "mine", "backupPassphrase": null }),
                "app.device_protected_backup",
            );
            if phrase_first {
                let shown = demo.ok(
                    "reveal_lost_phrase",
                    json!({ "walletId": wallet, "prompt": prompt() }),
                );
                assert_eq!(shown["phrase"], json!(mnemonic), "{why}");
            }
            std::fs::remove_dir(&blocker).unwrap();
            replace_pin(demo.caller(), SHORT).unwrap();
            assert!(!new_pin_due(&demo), "{why}");
            demo.ok("lock", json!({}));
            assert_eq!(
                unlock_pin(&demo, SHORT).unwrap()["state"],
                "unlocked",
                "{why}"
            );
        }
    }
}

/// "Use a passphrase" or "Add a passphrase" whose vault write failed, and then the phone loses the key:
/// the slot marked for that change says nothing any more, and a new PIN is due all the same.
#[test]
fn a_key_lost_after_a_failed_passphrase_change_leaves_a_new_pin() {
    for pin in [true, false] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let demo = if pin {
            let (demo, ..) = pin_wallet_backed_up(&store, &clock, false);
            unlock_pin(&demo, PIN).unwrap();
            demo
        } else {
            let demo = phone(&store, &clock);
            demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
            demo.ok("create_wallet", json!({ "wordCount": 12 }));
            demo
        };
        let blocker = (session_dir(&demo).join(dw_vault::VAULT_DIR)).join("vault.dwv.tmp");
        std::fs::create_dir(&blocker).unwrap();
        let (command, args) = if pin {
            (
                "pin_to_passphrase",
                json!({ "pin": PIN, "newPassphrase": "correct horse battery" }),
            )
        } else {
            (
                "add_passphrase",
                json!({ "newPassphrase": "correct horse battery", "prompt": prompt() }),
            )
        };
        demo.call(command, args).unwrap_err();
        assert!(
            !new_pin_due(&demo),
            "{command}: the phone still has the key"
        );
        let keys: Vec<String> = store.entries.lock().unwrap().keys().cloned().collect();
        store.invalidated.lock().unwrap().extend(keys);
        assert!(new_pin_due(&demo), "{command}");
        std::fs::remove_dir(&blocker).unwrap();
        replace_pin(demo.caller(), SHORT).unwrap();
        demo.ok("lock", json!({}));
        assert_eq!(
            unlock_pin(&demo, SHORT).unwrap()["state"],
            "unlocked",
            "{command}"
        );
    }
}

/// A wallet behind the phone's lock whose backup record was damaged once: that says nothing of a PIN it
/// never had, also after a new PIN's vault write failed.
#[test]
fn a_device_wallets_new_pin_stays_due_after_a_failed_try_whatever_the_record_said() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault_with_device", json!({ "prompt": prompt() }));
    demo.ok("create_wallet", json!({ "wordCount": 12 }));
    std::fs::write(backup_record(&demo), "{").unwrap();
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    let keys: Vec<String> = store.entries.lock().unwrap().keys().cloned().collect();
    store.invalidated.lock().unwrap().extend(keys);
    assert!(new_pin_due(&demo));
    let blocker = (session_dir(&demo).join(dw_vault::VAULT_DIR)).join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap_err();
    assert!(new_pin_due(&demo));
    std::fs::remove_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap();
    assert!(!new_pin_due(&demo));
}

/// "Use a passphrase" that changed the vault and left its marked PIN slot: a restore that then fails puts
/// the mark back too, so the passphrase still opens the wallet once the PIN was refused.
#[test]
fn a_failed_restore_keeps_the_mark_that_lets_the_passphrase_in() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, dir, blocker, wallet, _) = set_a_pin_whose_commit_failed(&store, &clock);
    std::fs::remove_dir(&blocker).unwrap();
    use_a_passphrase_stopped_after_the_change(&demo, &dir, "new words");
    demo.ok("lock", json!({}));
    let before = std::fs::read(dir.join("pin-unlock.json")).unwrap();
    demo.call(
        "recover_with_pin",
        json!({ "walletId": wallet, "mnemonic": TYPED, "bip39Passphrase": "", "pin": SHORT }),
    )
    .unwrap_err();
    assert_eq!(std::fs::read(dir.join("pin-unlock.json")).unwrap(), before);
    unlock_pin(&demo, PIN).unwrap_err();
    assert_eq!(
        demo.ok("unlock", json!({ "passphrase": "new words" }))["state"],
        "unlocked"
    );
}

/// Locked in that state, the wallet says that its key is lost, and asks for no passphrase nobody has.
#[test]
fn locked_after_a_failed_way_back_the_key_reads_as_lost() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    no_index_is_written_from(&demo, &store, 1);
    (store.bound_write_failures.lock().unwrap()).push_back((
        "dw-pin-".into(),
        DeviceStoreError::Failed("no space left".into()),
    ));
    replace_pin(demo.caller(), SHORT).unwrap_err();
    demo.ok("lock", json!({}));
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(
        (&status["pin"], &status["keyLost"], &status["newPinDue"]),
        (&json!(true), &json!(true), &Value::Null),
        "{status}"
    );
    // What became of the key can't be told from here: nothing gives way to an empty vault.
    assert!(!start_over_due(&demo));
    let e = start_over(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.restore_needed", "{e}");
}

/// An index that can't be read leaves the phrase only. A restore that then fails, and can't put that
/// index back, changes nothing of it: no wallet is added, and no new PIN takes the place of the phrase.
#[test]
fn a_failed_restore_that_cannot_put_back_an_unreadable_index_still_takes_the_phrase() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
    unlock_pin(&demo, PIN).unwrap();
    std::fs::write(session_dir(&demo).join("pin-unlock.json"), "{").unwrap();
    no_index_is_written_from(&demo, &store, 1);
    (store.bound_write_failures.lock().unwrap()).push_back((
        "dw-pin-".into(),
        DeviceStoreError::Failed("no space left".into()),
    ));
    demo.call(
        "recover_with_pin",
        json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "pin": SHORT }),
    )
    .unwrap_err();
    assert!(!session_dir(&demo).join("pin-unlock.json").exists());
    demo.err(
        "create_wallet",
        json!({ "wordCount": 12 }),
        "app.restore_needed",
    );
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.restore_needed", "{e}");
    let status = demo.ok("device_unlock_status", json!({}));
    assert_eq!(status["keyLost"], json!(true), "{status}");
}

/// A restore in the open wallet whose vault write failed, or landed and said it failed, leaves no dead
/// end: a wallet never backed up takes a new PIN, which keeps every wallet of the open vault.
#[test]
fn a_restore_that_failed_in_the_open_wallet_leaves_a_new_pin() {
    for (command, landed) in [
        ("recover_with_pin", false),
        ("recover_with_pin", true),
        ("recover_with_device", false),
        ("recover_with_device", true),
    ] {
        let why = format!("{command}, landed: {landed}");
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
        unlock_pin(&demo, PIN).unwrap();
        demo.ok("create_wallet", json!({ "wordCount": 12 }));
        lose_pin_key(&store);
        let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
        let blocker = vault.join("vault.dwv.tmp");
        if landed {
            fail_vault_writes(&vault, &UNCLEAR_NEW);
        } else {
            std::fs::create_dir(&blocker).unwrap();
        }
        let restore = json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "pin": NEW_PIN, "prompt": prompt() });
        demo.caller()(command, restore.clone()).expect_err(&why);
        if !landed {
            std::fs::remove_dir(&blocker).unwrap();
        }
        demo.err(command, restore, "app.new_pin_unsaved");
        assert!(new_pin_due(&demo), "{why}");
        replace_pin(demo.caller(), SHORT).expect(&why);
        assert_eq!(
            store.entries.lock().unwrap().len(),
            2,
            "{why}: a seal and its record"
        );
        demo.ok("close_network", json!({}));
        demo.open();
        let status = unlock_pin(&demo, SHORT).expect(&why);
        assert_eq!(status["state"], "unlocked", "{why}");
        assert_eq!(
            status["walletsWithSecrets"].as_array().unwrap().len(),
            2,
            "{why}"
        );
    }
}

/// A restore refused because the accounts couldn't be read wrote nothing: it says so, the PIN opens the
/// wallet as before, and the same restore goes through without a restart.
#[test]
fn a_restore_refused_before_the_write_can_be_tried_again() {
    for command in ["recover_with_pin", "recover_with_device"] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, true);
        unlock_pin(&demo, PIN).unwrap();
        let account = add_account(&demo, &wallet);
        demo.ok("lock", json!({}));
        let entries = || {
            let mut labels: Vec<_> = store.entries.lock().unwrap().keys().cloned().collect();
            labels.sort();
            labels
        };
        let before = entries();
        let rename = |from: &str, to: &str| {
            rusqlite::Connection::open(session_dir(&demo).join(dw_appdb::APP_DB_FILE))
                .unwrap()
                .execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
                .unwrap();
        };
        let restore = json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "pin": NEW_PIN, "prompt": prompt() });
        rename("settings_kv", "kept_aside");
        let refused = demo.caller()(command, restore.clone()).unwrap_err();
        rename("kept_aside", "settings_kv");
        assert_eq!(code(&refused), "storage", "{command}: {refused}");
        assert_eq!(
            refused["data"],
            json!({ "kind": "vaultUnchanged" }),
            "{command}"
        );
        assert_eq!(entries(), before, "{command}: no slot is left over");
        unlock_pin(&demo, PIN).expect(command);
        demo.ok("lock", json!({}));

        let recovered = demo.ok(command, restore);
        assert_eq!(recovered["walletsWithoutSecrets"], json!([]), "{command}");
        let keyed = &recovered["status"]["walletsWithSecrets"];
        assert!(
            keyed.as_array().unwrap().contains(&json!(account)),
            "{command}"
        );
    }
}

/// One that fails once the vault is replaced doesn't say that nothing changed: the new PIN opens the
/// wallet with its account, and the old one doesn't.
#[test]
fn a_restore_that_fails_after_the_write_does_not_say_that_nothing_changed() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, true);
    unlock_pin(&demo, PIN).unwrap();
    let account = add_account(&demo, &wallet);
    demo.ok("lock", json!({}));
    let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
    fail_vault_writes(&vault, &[dw_vault::fault::Fault::ReadBack]);
    let restore =
        json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "pin": NEW_PIN });
    let failed = demo.caller()("recover_with_pin", restore).unwrap_err();
    assert!(failed["data"].is_null(), "{failed}");
    demo.ok("lock", json!({}));
    unlock_pin(&demo, PIN).unwrap_err();
    let status = unlock_pin(&demo, NEW_PIN).unwrap();
    let keyed = status["walletsWithSecrets"].as_array().unwrap();
    assert!(keyed.contains(&json!(account)), "{status}");
}

/// Every phrase is backed up: only then does such a restore ask for the restart that lets it through.
/// While the phone can't say, a wallet nobody wrote down may still get its new PIN.
#[test]
fn a_restore_that_failed_names_a_restart_only_once_every_phrase_is_backed_up() {
    for backed_up in [false, true] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, mnemonic) = open_with_a_lost_key(&store, &clock, backed_up);
        let blocker = session_dir(&demo)
            .join(dw_vault::VAULT_DIR)
            .join("vault.dwv.tmp");
        std::fs::create_dir(&blocker).unwrap();
        let restore = json!({ "walletId": wallet, "mnemonic": mnemonic, "bip39Passphrase": "", "pin": NEW_PIN });
        demo.caller()("recover_with_pin", restore.clone()).unwrap_err();
        std::fs::remove_dir(&blocker).unwrap();
        store.set_unavailable(Some(DeviceUnavailableReason::NoHardware));
        let refusal = if backed_up {
            "app.device_unlock_restart"
        } else {
            "app.restore_needed"
        };
        demo.err("recover_with_pin", restore, refusal);
        store.set_unavailable(None);
        assert_eq!(new_pin_due(&demo), !backed_up);
    }
}

fn show_phrase(
    call: impl Fn(&str, Value) -> Result<Value, Value>,
    wallet: &str,
) -> Result<Value, Value> {
    call(
        "reveal_lost_phrase",
        json!({ "walletId": wallet, "prompt": prompt() }),
    )
}

/// Answers the check `revealed` came with; what the command says of saving it.
fn write_down(demo: &Demo, revealed: &Value) -> Value {
    let words: Vec<&str> = revealed["phrase"].as_str().unwrap().split(' ').collect();
    let answers: Vec<&str> = (revealed["check"]["positions"].as_array().unwrap().iter())
        .map(|p| words[p.as_u64().unwrap() as usize])
        .collect();
    demo.ok(
        "confirm_phrase_backup",
        json!({ "ticket": revealed["check"]["ticket"], "words": answers }),
    )
}

fn backup_state(demo: &Demo) -> Value {
    demo.ok("phrase_backups", json!({}))[0]["state"].clone()
}

/// The phone lost the key and nobody wrote the phrase down: the open wallet shows it behind the
/// phone's own lock, asked each time, and that changes nothing kept anywhere.
#[test]
fn the_open_wallet_shows_an_unwritten_phrase_behind_the_phones_lock_each_time() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = open_with_a_lost_key(&store, &clock, false);
    demo.behind_lock_gate();
    let files = || {
        let file = |name: &str| std::fs::read(session_dir(&demo).join(name)).ok();
        (
            file("pin-unlock.json"),
            file("vault/vault.dwv"),
            file("phrase-backup.json"),
        )
    };
    let mut entries = pin_entries(&store);
    entries.sort();
    let before = files();
    let prompts = store.prompt_count();
    for asked in 1..=2 {
        let revealed = show_phrase(demo.caller(), &wallet).unwrap();
        assert_eq!(revealed["phrase"], json!(mnemonic));
        assert_eq!(store.prompt_count(), prompts + asked, "asked each time");
    }
    for (outcome, refusal) in [
        (Outcome::Cancel, "app.device_unlock_cancelled"),
        (Outcome::LockOut, "app.device_unlock_locked_out"),
        (Outcome::Timeout, "app.device_unlock_timeout"),
    ] {
        store.then(outcome);
        let e = show_phrase(demo.caller(), &wallet).unwrap_err();
        assert_eq!(code(&e), refusal, "{e}");
        assert!(!e.to_string().contains(&mnemonic));
    }
    let mut after = pin_entries(&store);
    after.sort();
    assert_eq!((after, files()), (entries, before));
    assert!(new_pin_due(&demo));
}

/// Every other state keeps the phrase behind the PIN, with nothing asked.
#[test]
fn an_unwritten_phrase_stays_behind_the_pin_in_every_other_state() {
    let refused = |demo: &Demo, store: &FakeStore, wallet: &str, why: &str| {
        let prompts = store.prompt_count();
        let e = show_phrase(demo.caller(), wallet).unwrap_err();
        assert_eq!(code(&e), why, "{e}");
        assert_eq!(store.prompt_count(), prompts, "nothing asked: {why}");
    };
    // The PIN works, and then its biometric item alone.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, false);
    unlock_pin(&demo, PIN).unwrap();
    refused(&demo, &store, &wallet, "app.pin_required");
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    lose_pin_key(&store);
    refused(&demo, &store, &wallet, "app.pin_required");

    // The tries were used up on a backed-up wallet.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    nine_wrong(&demo, &clock, &wallet);
    reveal_grant(demo.caller(), &wallet, OTHER).unwrap_err();
    refused(&demo, &store, &wallet, "app.restore_needed");
    // Nor once its backup record is damaged and it reads as never backed up.
    std::fs::write(backup_record(&demo), "{").unwrap();
    refused(&demo, &store, &wallet, "app.restore_needed");
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    assert_eq!(backup_state(&demo), json!("pending"));
    refused(&demo, &store, &wallet, "app.restore_needed");

    // The key is lost, and the phrase is backed up.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, true);
    refused(&demo, &store, &wallet, "app.restore_needed");

    // Another wallet's phrase is not backed up; this one's is.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
    unlock_pin(&demo, PIN).unwrap();
    let other = demo.ok("create_wallet", json!({ "wordCount": 12 }));
    back_up(&demo, &wallet, &mnemonic);
    lose_pin_key(&store);
    refused(&demo, &store, &wallet, "app.pin_required");
    let revealed = show_phrase(demo.caller(), other["walletId"].as_str().unwrap()).unwrap();
    assert_eq!(revealed["phrase"], other["mnemonic"]);

    // Locked, or a phone whose lock can't be asked.
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
    for reason in [
        DeviceUnavailableReason::OsTooOld,
        DeviceUnavailableReason::NoHardware,
    ] {
        store.set_unavailable(Some(reason));
        refused(&demo, &store, &wallet, "app.restore_needed");
    }
    store.set_unavailable(None);
    demo.behind_lock_gate();
    demo.ok("lock", json!({}));
    refused(&demo, &store, &wallet, "app.restore_needed");
}

/// A phone with no lock left to ask: the rule of a new PIN, no looser.
#[test]
fn an_unwritten_phrase_asks_the_phones_lock_only_where_there_is_one() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = open_with_a_lost_key(&store, &clock, false);
    store.set_unavailable(Some(DeviceUnavailableReason::NoSecureLockScreen));
    let prompts = store.prompt_count();
    assert!(new_pin_due(&demo));
    let revealed = show_phrase(demo.caller(), &wallet).unwrap();
    assert_eq!(revealed["phrase"], json!(mnemonic));
    assert_eq!(store.prompt_count(), prompts);
}

/// The answer goes by what holds once the phone's lock answered, not by what held when it was asked.
#[test]
fn an_unwritten_phrase_goes_by_what_holds_once_the_phones_lock_answered() {
    for locked in [false, true] {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
        let prompts = store.prompt_count();
        let open = store.hold_prompt();
        let call = demo.caller();
        let state = demo.handle().state::<AppState>();
        std::thread::scope(|s| {
            let shown = s.spawn(|| show_phrase(call, &wallet));
            eventually(|| store.prompt_count() > prompts);
            if locked {
                let session = tauri::async_runtime::block_on(state.session()).unwrap();
                drop(session.vault().lock());
            } else {
                let limit = tauri::async_runtime::block_on(state.device.pin_limit());
                crate::phrase_backup::record(
                    &session_dir(&demo),
                    &wallet,
                    crate::phrase_backup::PhraseBackup::Verified,
                    &limit,
                )
                .unwrap();
            }
            drop(open);
            let e = shown.join().unwrap().unwrap_err();
            assert_eq!(code(&e), "app.restore_needed", "locked: {locked}: {e}");
        });
    }
}

fn add_account(demo: &Demo, wallet: &str) -> String {
    let state = demo.handle().state::<AppState>();
    tauri::async_runtime::block_on(async {
        let session = state.session().await.unwrap();
        let id = session.add_account(wallet.parse().unwrap(), None).await;
        id.unwrap().to_string()
    })
}

fn backup_states(demo: &Demo) -> Vec<(String, String)> {
    let facts = demo.ok("phrase_backups", json!({}));
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    (facts.as_array().unwrap().iter())
        .map(|f| (text(&f["walletId"]), text(&f["state"])))
        .collect()
}

/// An account is backed up when its own words were checked, or when its wallet is. Its words say nothing
/// about the wallet: while that one is pending the last wrong PIN destroys nothing, and only what is
/// pending is shown without the PIN once its key is lost.
#[test]
fn an_account_is_backed_up_by_its_own_words_or_its_wallets() {
    use crate::phrase_backup::PhraseBackup::{Pending, Verified};
    for (of_wallet, of_account) in [
        (Pending, Pending),
        (Pending, Verified),
        (Verified, Pending),
        (Verified, Verified),
    ] {
        let case = format!("{of_wallet:?}, {of_account:?}");
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, false);
        unlock_pin(&demo, PIN).unwrap();
        let account = add_account(&demo, &wallet);
        for (id, fact) in [(&wallet, of_wallet), (&account, of_account)] {
            let state = demo.handle().state::<AppState>();
            let limit = tauri::async_runtime::block_on(state.device.pin_limit());
            crate::phrase_backup::record(&session_dir(&demo), id, fact, &limit).unwrap();
        }
        let wallet_pending = of_wallet == Pending;
        let account_pending = wallet_pending && of_account == Pending;
        let text = |pending| if pending { "pending" } else { "verified" }.to_owned();
        let mut states = vec![
            (wallet.clone(), text(wallet_pending)),
            (account.clone(), text(account_pending)),
        ];
        states.sort();
        assert_eq!(backup_states(&demo), states, "{case}");

        demo.ok("lock", json!({}));
        let wrong = unlock_pin(&demo, NEW_PIN).unwrap_err();
        assert_eq!(code(&wrong), "app.pin_wrong", "{case}: {wrong}");
        assert_eq!(
            wrong["data"]["attemptsLeft"].is_null(),
            wallet_pending,
            "{case}: {wrong}"
        );
        unlock_pin(&demo, PIN).unwrap();

        lose_pin_key(&store);
        for (id, pending) in [(&wallet, wallet_pending), (&account, account_pending)] {
            match show_phrase(demo.caller(), id) {
                Ok(_) => assert!(pending, "{case}"),
                Err(e) => assert!(
                    !pending && ["app.pin_required", "app.restore_needed"].contains(&code(&e)),
                    "{case}: {e}"
                ),
            }
        }
    }
}

/// Removing a wallet removes its accounts, and what the app kept of them.
#[test]
fn a_removed_wallets_accounts_leave_no_backup_record() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, true);
    unlock_pin(&demo, PIN).unwrap();
    let account = add_account(&demo, &wallet);
    let state = demo.handle().state::<AppState>();
    let limit = tauri::async_runtime::block_on(state.device.pin_limit());
    let pending = crate::phrase_backup::PhraseBackup::Pending;
    crate::phrase_backup::record(&session_dir(&demo), &account, pending, &limit).unwrap();
    drop(limit);
    let wipe = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": { "kind": "pin", "pin": PIN } }),
    );
    demo.ok(
        "remove_wallet",
        json!({ "walletId": wallet, "grantId": wipe["id"], "accounts": [account] }),
    );
    assert_eq!(demo.ok("list_wallets", json!({})), json!([]));
    assert!(
        (crate::phrase_backup::read(&session_dir(&demo))
            .unwrap()
            .wallets)
            .is_empty(),
        "no record stays"
    );
}

/// An account that went before a removal failed isn't named at the next try: what the app kept of it
/// goes at once, and what it keeps of the wallet stays.
#[test]
fn a_removal_that_stops_half_way_forgets_the_account_that_went() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, true);
    unlock_pin(&demo, PIN).unwrap();
    let account = add_account(&demo, &wallet);
    let state = demo.handle().state::<AppState>();
    let limit = tauri::async_runtime::block_on(state.device.pin_limit());
    let pending = crate::phrase_backup::PhraseBackup::Pending;
    crate::phrase_backup::record(&session_dir(&demo), &account, pending, &limit).unwrap();
    drop(limit);
    let wipe = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "wipe" }, "walletId": wallet, "credential": { "kind": "pin", "pin": PIN } }),
    );
    // The first three are the account's wipe, whose file is there after the first. None of the wallet's three lands.
    let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
    let mut faults = [Fault::Move; 6];
    faults[0] = Fault::DirSync;
    fail_vault_writes(&vault, &faults);
    let failed = demo.caller()(
        "remove_wallet",
        json!({ "walletId": wallet, "grantId": wipe["id"], "accounts": [account] }),
    );
    assert!(failed.is_err(), "{failed:?}");
    let listed = demo.ok("wallet_load_states", json!({}));
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed[0]["walletId"], json!(wallet));
    let kept = crate::phrase_backup::read(&session_dir(&demo)).unwrap();
    let kept: Vec<_> = kept.wallets.into_keys().collect();
    assert_eq!(kept, [wallet]);
}

/// Written down, it is shown no more, and the new PIN stays offered: until that PIN is in force, and
/// for no key lost after it.
#[test]
fn a_phrase_written_down_in_the_open_wallet_counts_and_leaves_the_new_pin_offered() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
    let revealed = show_phrase(demo.caller(), &wallet).unwrap();
    assert_eq!(write_down(&demo, &revealed), json!(true), "saved");
    assert_eq!(backup_state(&demo), json!("verified"));
    assert!(new_pin_due(&demo), "stays offered");
    let prompts = store.prompt_count();
    let e = show_phrase(demo.caller(), &wallet).unwrap_err();
    assert_eq!(code(&e), "app.pin_required", "{e}");
    assert_eq!(store.prompt_count(), prompts);
    // Also after a try that could not be saved.
    let blocker = session_dir(&demo)
        .join(dw_vault::VAULT_DIR)
        .join("vault.dwv.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.new_pin_unsaved", "{e}");
    assert!(new_pin_due(&demo), "stays offered");
    std::fs::remove_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap();
    assert!(!new_pin_due(&demo));
    // The new PIN's key goes too. This time the phrase was backed up before that.
    let old = store.invalidated.lock().unwrap().clone();
    let seal = (pin_entries(&store).into_iter())
        .find(|l| l.starts_with("dw-pin-") && !old.contains(l))
        .unwrap();
    store.invalidated.lock().unwrap().push(seal);
    assert!(!new_pin_due(&demo));
    let e = replace_pin(demo.caller(), OTHER).unwrap_err();
    assert_eq!(code(&e), "app.restore_needed", "{e}");
}

/// An approval the biometric item gave shows the phone had a way in after all: the offer kept for the
/// written-down phrase is over, and a key lost later is judged anew.
#[test]
fn an_approval_ends_the_new_pin_kept_for_a_written_down_phrase() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, false);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    lose_pin_key(&store);
    let item = (store.entries.lock().unwrap().keys())
        .find(|l| l.starts_with("dw-biounlock-pin-"))
        .unwrap()
        .clone();
    store.invalidated.lock().unwrap().push(item.clone());
    let revealed = show_phrase(demo.caller(), &wallet).unwrap();
    write_down(&demo, &revealed);
    assert!(new_pin_due(&demo));
    // The store finds the item again, and it approves a payment.
    store.invalidated.lock().unwrap().retain(|l| *l != item);
    demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "spend", "maxDuffs": 1 }, "walletId": wallet, "credential": { "kind": "biometric", "prompt": prompt() } }),
    );
    store.invalidated.lock().unwrap().push(item);
    assert!(!new_pin_due(&demo));
}

/// Shown and not written down, the phrase changes nothing: a damaged record still takes it.
#[test]
fn a_phrase_only_shown_keeps_no_new_pin_past_a_damaged_record() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
    show_phrase(demo.caller(), &wallet).unwrap();
    std::fs::write(backup_record(&demo), "{").unwrap();
    assert!(!new_pin_due(&demo));
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    assert_eq!(backup_state(&demo), json!("pending"));
    assert!(!new_pin_due(&demo));
}

/// On a full disk the phrase still counts as backed up, and the answer says it was not saved. The new
/// PIN, set once there is room, saves it too.
#[test]
fn a_phrase_written_down_counts_though_the_phone_could_not_save_that() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
    let record = backup_record(&demo);
    let saved = || std::fs::read_to_string(&record).unwrap();
    let blocker = record.with_extension("json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let revealed = show_phrase(demo.caller(), &wallet).unwrap();
    assert_eq!(write_down(&demo, &revealed), json!(false), "not saved");
    assert!(!saved().contains("verified"), "{}", saved());
    assert_eq!(backup_state(&demo), json!("verified"));
    let e = show_phrase(demo.caller(), &wallet).unwrap_err();
    assert_eq!(code(&e), "app.pin_required", "{e}");
    assert!(new_pin_due(&demo), "stays offered");
    std::fs::remove_dir(&blocker).unwrap();
    replace_pin(demo.caller(), SHORT).unwrap();
    assert!(saved().contains("verified"), "{}", saved());
}

/// The phone's lock refused, or the phrase backed up while its prompt was up: no new PIN.
#[test]
fn a_new_pin_goes_by_what_holds_once_the_phones_lock_answered() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = open_with_a_lost_key(&store, &clock, false);
    let before = pin_entries(&store);
    store.then(Outcome::Cancel);
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.device_unlock_cancelled");
    assert!(new_pin_due(&demo), "asked again");
    let prompts = store.prompt_count();
    let open = store.hold_prompt();
    let call = demo.caller();
    let state = demo.handle().state::<AppState>();
    std::thread::scope(|s| {
        let set = s.spawn(|| replace_pin(call, SHORT));
        eventually(|| store.prompt_count() > prompts);
        let limit = tauri::async_runtime::block_on(state.device.pin_limit());
        crate::phrase_backup::record(
            &session_dir(&demo),
            &wallet,
            crate::phrase_backup::PhraseBackup::Verified,
            &limit,
        )
        .unwrap();
        drop(limit);
        drop(open);
        let e = set.join().unwrap().unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "{e}");
    });
    assert_eq!(pin_entries(&store), before);
}

/// A new PIN the store can't keep, or a vault that refuses the change, leaves the wallet open and
/// its new PIN still due; the next one goes through.
#[test]
fn a_new_pin_that_could_not_be_kept_can_be_set_again() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = open_with_a_lost_key(&store, &clock, false);
    let mut before = pin_entries(&store);
    before.sort();
    *store.no_bound_hardware.lock().unwrap() = true;
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.pin_unavailable", "{e}");
    *store.no_bound_hardware.lock().unwrap() = false;
    let mut after = pin_entries(&store);
    after.sort();
    assert_eq!(after, before);
    assert!(new_pin_due(&demo));
    // The wallet locks right after the seal is written: the vault's key is gone from memory.
    let state = demo.handle().state::<AppState>();
    let session = tauri::async_runtime::block_on(state.session()).unwrap();
    *store.after_bound_write.lock().unwrap() =
        Some((2, Box::new(move || drop(session.vault().lock()))));
    let e = replace_pin(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "vault.locked", "{e}");
    let mut after = pin_entries(&store);
    after.sort();
    assert_eq!(after, before);
    assert_eq!(
        demo.ok("device_unlock_status", json!({}))["pin"],
        json!(true)
    );
}

/// The commands that give the vault a wallet's keys, beside `create_wallet`: the files are not there,
/// so only the lock and the refusals before it are reached.
fn other_ways_in(demo: &Demo) -> [(&'static str, Value); 5] {
    let file = session_dir(demo).join("no-such-file");
    let state = demo.handle().state::<AppState>();
    state
        .chosen_files
        .record_chosen(file.clone(), crate::shell::files::FilePurpose::WalletFile);
    let options = json!({ "birthHeight": 0 });
    [
        (
            "import_wallet",
            json!({ "mnemonic": TYPED, "bip39Passphrase": null, "options": options }),
        ),
        (
            "restore_backup",
            json!({ "path": file, "passphrase": "typed" }),
        ),
        (
            "import_dump_wallet",
            json!({ "path": file, "options": options }),
        ),
        (
            "import_wallet_dat",
            json!({ "path": file, "walletPassphrase": null, "options": options }),
        ),
        (
            "import_key_material",
            json!({ "material": { "kind": "hdSeed", "seedHex": "11".repeat(64) }, "options": options }),
        ),
    ]
}

/// While a PIN attempt has its turn, nothing that would change what the last one may do goes on:
/// not a wallet added on any path, not a backup recorded.
#[test]
fn no_wallet_and_no_backup_record_changes_during_a_pin_attempt() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    let mut commands = other_ways_in(&demo).to_vec();
    commands.extend([
        ("create_wallet", json!({ "wordCount": 12 })),
        (
            "confirm_phrase_backup",
            json!({ "ticket": "none", "words": [] }),
        ),
        ("adopt_phrase_backups", json!({ "later": [] })),
    ]);
    let state = demo.handle().state::<AppState>();
    let turn = tauri::async_runtime::block_on(state.device.pin_turn());
    let call = demo.caller();
    std::thread::scope(|s| {
        let calls: Vec<_> = commands
            .into_iter()
            .map(|(command, args)| (command, s.spawn(move || call(command, args))))
            .collect();
        std::thread::sleep(Duration::from_secs(2));
        let went_on: Vec<_> = (calls.iter())
            .filter(|(_, c)| c.is_finished())
            .map(|(command, _)| *command)
            .collect();
        drop(turn);
        assert_eq!(went_on, [""; 0]);
        for (command, c) in calls {
            let answer = c.join().unwrap();
            assert!(
                answer.is_ok() || code(&answer.clone().unwrap_err()) != "app.restore_needed",
                "{command}: {answer:?}"
            );
        }
    });
}

/// The other order: the last attempt is under way when a wallet is added. The wallet waits for it,
/// and is refused once the PIN is gone, or it would go with the vault at the next lock.
#[test]
fn a_wallet_added_during_the_last_wrong_pin_waits_for_it_and_is_refused() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet(&store, &clock);
    unlock_pin(&demo, PIN).unwrap();
    nine_wrong(&demo, &clock, &wallet);
    let (counted, on_counted) = std::sync::mpsc::channel();
    let (go_on, held) = std::sync::mpsc::channel::<()>();
    *store.after_bound_write.lock().unwrap() = Some((
        1,
        Box::new(move || {
            let _ = counted.send(());
            let _ = held.recv_timeout(HELD);
        }),
    ));
    let call = demo.caller();
    std::thread::scope(|s| {
        let last = s.spawn(|| reveal_grant(call, &wallet, OTHER));
        on_counted.recv_timeout(HELD).unwrap();
        let added = s.spawn(|| call("create_wallet", json!({ "wordCount": 12 })));
        std::thread::sleep(Duration::from_millis(500));
        assert!(!added.is_finished(), "a wallet was added under an attempt");
        go_on.send(()).unwrap();
        let e = last.join().unwrap().unwrap_err();
        assert_eq!(code(&e), "app.pin_destroyed", "{e}");
        let e = added.join().unwrap().unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "{e}");
    });
    // Every other way in says the same, and nothing was added or recorded.
    for (command, args) in other_ways_in(&demo) {
        demo.err(command, args, "app.restore_needed");
    }
    assert_eq!(
        demo.ok("phrase_backups", json!({})),
        json!([{ "walletId": wallet, "state": "verified" }])
    );
    assert_eq!(
        demo.ok("list_wallets", json!({})).as_array().unwrap().len(),
        1
    );
}

fn start_over(
    call: impl Fn(&str, Value) -> Result<Value, Value>,
    pin: &str,
) -> Result<Value, Value> {
    call(
        "start_over_with_pin",
        json!({ "pin": pin, "prompt": prompt() }),
    )
}

fn start_over_due(demo: &Demo) -> bool {
    demo.ok("device_unlock_status", json!({}))["startOverDue"] == json!(true)
}

fn vault_file(demo: &Demo) -> Vec<u8> {
    let vault = session_dir(demo).join(dw_vault::VAULT_DIR);
    std::fs::read(vault.join("vault.dwv")).unwrap()
}

/// The copies kept of replaced vaults.
fn kept_vaults(demo: &Demo) -> Vec<Vec<u8>> {
    let vault = session_dir(demo).join(dw_vault::VAULT_DIR);
    (std::fs::read_dir(vault).unwrap().map(Result::unwrap))
        .filter(|e| {
            let name = e.file_name();
            name.to_string_lossy().starts_with("vault.dwv.replaced-")
        })
        .map(|e| std::fs::read(e.path()).unwrap())
        .collect()
}

/// A locked wallet nobody wrote down, whose key the phone lost.
fn locked_with_a_lost_key(
    store: &Arc<FakeStore>,
    clock: &Arc<FakeClock>,
) -> (Demo, String, String) {
    let wallet = pin_wallet_backed_up(store, clock, false);
    lose_pin_key(store);
    wallet
}

/// The PIN's seal of the vault in force.
fn lose_new_pin_key(store: &FakeStore) {
    let old = store.invalidated.lock().unwrap().clone();
    let seal = (pin_entries(store).into_iter())
        .find(|l| l.starts_with("dw-pin-") && !old.contains(l))
        .unwrap();
    store.invalidated.lock().unwrap().push(seal);
}

fn wipe(demo: &Demo, pin: &str) -> Value {
    let credential = json!({ "kind": "pin", "pin": pin });
    for wallet in demo.ok("list_wallets", json!({})).as_array().unwrap() {
        let id = wallet["walletId"].as_str().unwrap();
        let grant = demo.ok(
            "authorize",
            json!({ "purpose": { "kind": "wipe" }, "walletId": id, "credential": credential }),
        );
        demo.ok(
            "remove_wallet",
            json!({ "walletId": id, "grantId": grant["id"], "accounts": [] }),
        );
    }
    demo.ok("destroy_vault", json!({ "credential": credential }))
}

/// Locked while mixing goes on, the old key is still in memory: a start over locks fully before the vault
/// gives way.
#[test]
fn a_start_over_ends_mixing_that_goes_on_while_locked() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = pin_wallet_backed_up(&store, &clock, false);
    demo.ok("lock", json!({}));
    let mixing = demo.ok("unlock_with_pin", json!({ "pin": PIN, "mixingOnly": true }));
    assert_eq!(mixing["state"], "unlockedMixingOnly", "{mixing}");
    let old = vault_file(&demo);
    lose_pin_key(&store);
    assert!(start_over_due(&demo));
    let done = start_over(demo.caller(), SHORT).unwrap();
    assert_eq!(done["walletsWithoutSecrets"], json!([wallet]));
    assert_eq!(done["status"]["state"], "unlocked", "{done}");
    assert_eq!(kept_vaults(&demo), vec![old]);
}

/// The phone lost the key of a wallet nobody wrote down: an empty vault under a new PIN takes the old
/// one's place, the wallet stays, and its phrase brings the keys back. A second start over keeps both
/// old files, and Wipe deletes them.
#[test]
fn a_start_over_keeps_the_wallet_and_the_old_vault_until_a_wipe() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, false);
    assert!(!start_over_due(&demo), "the PIN works");
    let e = start_over(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.pin_required", "{e}");
    lose_pin_key(&store);
    assert!(start_over_due(&demo));
    let (first, prompts) = (vault_file(&demo), store.prompt_count());

    let done = start_over(demo.caller(), SHORT).unwrap();
    assert_eq!(store.prompt_count(), prompts + 1);
    assert_eq!(done["walletsWithoutSecrets"], json!([wallet]));
    assert_eq!(done["status"]["state"], "unlocked", "{done}");
    assert_eq!(done["status"]["walletsWithSecrets"], json!([]));
    assert_eq!(done["status"]["replacedVaultCopies"], 1);
    assert_eq!(kept_vaults(&demo), vec![first.clone()]);
    assert_eq!(pin_entries(&store).len(), 2, "a seal and its record");

    // The new PIN opens it after a restart. The wallet is there with no phrase to show or back up.
    demo.ok("close_network", json!({}));
    demo.open();
    assert_eq!(unlock_pin(&demo, SHORT).unwrap()["state"], "unlocked");
    let wallets = demo.ok("list_wallets", json!({}));
    assert_eq!(wallets[0]["walletId"], json!(wallet));
    let grant = demo.ok(
        "authorize",
        json!({ "purpose": { "kind": "revealSecret" }, "walletId": wallet, "credential": { "kind": "pin", "pin": SHORT } }),
    );
    demo.err(
        "reveal_mnemonic",
        json!({ "walletId": wallet, "grantId": grant["id"] }),
        "vault.no_secret",
    );
    assert_ne!(backup_state(&demo), json!("verified"));

    // The key goes again before the wallet is back: the empty vault gives way too.
    demo.ok("lock", json!({}));
    let second = vault_file(&demo);
    lose_new_pin_key(&store);
    assert!(start_over_due(&demo));
    start_over(demo.caller(), OTHER).unwrap();
    let mut kept = kept_vaults(&demo);
    let mut old = vec![first, second];
    kept.sort();
    old.sort();
    assert_eq!(kept, old);

    // Another phrase is another wallet; the wallet's own brings its keys back.
    let another = import(&demo, TYPED).unwrap();
    assert_ne!(another, json!(wallet));
    assert_eq!(import(&demo, &mnemonic).unwrap(), json!(wallet));
    let status = demo.ok("lock_status", json!({}));
    assert_eq!(status["walletsWithSecrets"].as_array().unwrap().len(), 2);
    assert_eq!(wipe(&demo, OTHER)["replacedVaultCopies"], Value::Null);
    assert!(kept_vaults(&demo).is_empty());
}

/// A backup from before the PIN brings a wallet back whose key the phone lost: the locked app says that
/// one is there, a start over leaves it, and its passphrase restores the keys. After a second start over,
/// with the wallet still without its keys, it says so again.
#[test]
fn a_backup_from_before_the_pin_gives_the_keys_back_after_a_start_over() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let demo = phone(&store, &clock);
    demo.ok("create_vault", json!({ "passphrase": "before" }));
    let wallet = demo.ok("create_wallet", json!({ "wordCount": 12 }))["walletId"].clone();
    demo.ok("adopt_phrase_backups", json!({ "later": [] }));
    crate::device_unlock_tests::wait_for_a_backup(&demo);
    let told = || demo.ok("device_unlock_status", json!({}))["earlierBackup"].clone();
    demo.ok(
        "passphrase_to_pin",
        json!({ "passphrase": "before", "newPin": PIN }),
    );
    demo.ok("lock", json!({}));
    assert_eq!(told(), Value::Null, "the PIN works");
    lose_pin_key(&store);
    assert_eq!(told(), "here");
    demo.err("backups", json!({}), "vault.locked");

    start_over(demo.caller(), SHORT).unwrap();
    assert_eq!(told(), Value::Null, "open: the list says it");
    demo.ok("lock", json!({}));
    lose_new_pin_key(&store);
    assert_eq!(told(), "here");
    start_over(demo.caller(), OTHER).unwrap();

    let listed = demo.ok("backups", json!({}));
    let of = |b: &&Value| b["walletId"] == wallet;
    let path = listed.as_array().unwrap().iter().find(of).unwrap()["path"].clone();
    let restore = |passphrase: &str| json!({ "path": path, "passphrase": passphrase });
    demo.err(
        "restore_backup",
        restore("wrong"),
        "backup.wrong_passphrase",
    );
    assert_eq!(
        demo.ok("restore_backup", restore("before")),
        json!([wallet])
    );
    let status = demo.ok("lock_status", json!({}));
    assert_eq!(status["walletsWithSecrets"], json!([wallet]));
}

/// A wallet that never had a passphrase has no backup to name, and a folder that can't be read is never
/// taken for an empty one.
#[test]
fn a_locked_app_names_no_backup_that_is_not_there_and_says_when_it_cannot_tell() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _, _) = locked_with_a_lost_key(&store, &clock);
    let told = || demo.ok("device_unlock_status", json!({}))["earlierBackup"].clone();
    assert_eq!(told(), Value::Null);
    let folder = session_dir(&demo).join("backups");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::write(&folder, b"no folder").unwrap();
    assert_eq!(told(), "unknown");
}

/// Wherever it can't be told that the phone lost the key, only the recovery phrase is taken, and
/// nothing changes.
#[test]
fn a_start_over_is_refused_unless_the_phone_surely_lost_the_key() {
    type Change = fn(&Demo, &FakeStore, &FakeClock, &str, &str);
    let cases: [(&str, bool, Change); 8] = [
        ("backed up", true, |_, store, _, _, _| lose_pin_key(store)),
        ("wrong PINs", true, |demo, _, clock, _, _| {
            for _ in 0..PIN_MAX_ATTEMPTS {
                clock.advance_secs(10 * 86_400 * 40);
                unlock_pin(demo, OTHER).unwrap_err();
            }
        }),
        ("no record", false, |demo, store, _, _, _| {
            std::fs::remove_file(backup_record(demo)).unwrap();
            demo.ok("adopt_phrase_backups", json!({ "later": [] }));
            lose_pin_key(store);
        }),
        ("a damaged record", false, |demo, store, _, _, _| {
            std::fs::write(backup_record(demo), "{").unwrap();
            lose_pin_key(store);
        }),
        (
            "wrong PINs, and a record that says otherwise since",
            true,
            |demo, _, clock, wallet, _| {
                for _ in 0..PIN_MAX_ATTEMPTS {
                    clock.advance_secs(10 * 86_400 * 40);
                    unlock_pin(demo, OTHER).unwrap_err();
                }
                let state = demo.handle().state::<AppState>();
                let limit = tauri::async_runtime::block_on(state.device.pin_limit());
                let pending = crate::phrase_backup::PhraseBackup::Pending;
                crate::phrase_backup::record(&session_dir(demo), wallet, pending, &limit).unwrap();
            },
        ),
        (
            "a restored backup, and a restore with a wrong phrase",
            false,
            |demo, store, _, wallet, _| {
                std::fs::remove_file(session_dir(demo).join("pin-install-mark")).unwrap();
                lose_pin_key(store);
                let restore = json!({ "walletId": wallet, "mnemonic": TYPED, "bip39Passphrase": "", "pin": SHORT });
                demo.err("recover_with_pin", restore, "vault.recovery_mismatch");
                assert!(session_dir(demo).join("pin-install-mark").exists());
            },
        ),
        ("a restored backup", false, |demo, store, _, _, _| {
            std::fs::remove_file(session_dir(demo).join("pin-install-mark")).unwrap();
            lose_pin_key(store);
        }),
        (
            "a phrase of two backed up",
            false,
            |demo, store, _, _, _| {
                unlock_pin(demo, PIN).unwrap();
                let made = demo.ok("create_wallet", json!({ "wordCount": 12 }));
                let text = |key: &str| made[key].as_str().unwrap().to_owned();
                back_up(demo, &text("walletId"), &text("mnemonic"));
                demo.ok("lock", json!({}));
                lose_pin_key(store);
            },
        ),
    ];
    for (why, backed_up, change) in cases {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, mnemonic) = pin_wallet_backed_up(&store, &clock, backed_up);
        demo.behind_lock_gate();
        change(&demo, &store, &clock, &wallet, &mnemonic);
        let (before, prompts) = (vault_file(&demo), store.prompt_count());
        assert!(!start_over_due(&demo), "{why}");
        let e = start_over(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "{why}: {e}");
        // Also from a new session.
        demo.ok("close_network", json!({}));
        demo.open();
        let e = start_over(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "{why}: {e}");
        assert_eq!(vault_file(&demo), before, "{why}");
        assert_eq!(store.prompt_count(), prompts, "{why}");
        assert!(kept_vaults(&demo).is_empty(), "{why}");
    }
}

/// The phone has no lock to ask, or its store can't say what became of the key: nothing changes.
#[test]
fn a_start_over_needs_the_phones_lock_and_a_store_that_answers() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = locked_with_a_lost_key(&store, &clock);
    let before = vault_file(&demo);
    for (reason, refusal) in [
        (
            DeviceUnavailableReason::NoSecureLockScreen,
            "app.device_unlock_unavailable",
        ),
        (
            DeviceUnavailableReason::OsTooOld,
            "app.device_unlock_unsupported",
        ),
    ] {
        store.set_unavailable(Some(reason));
        let e = start_over(demo.caller(), SHORT).unwrap_err();
        assert_eq!(code(&e), refusal, "{reason:?}: {e}");
    }
    store.set_unavailable(None);
    *store.state_error.lock().unwrap() = Some(DeviceStoreError::Failed("busy".into()));
    let e = start_over(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.device_unlock_failed", "{e}");
    *store.state_error.lock().unwrap() = None;
    assert_eq!(vault_file(&demo), before);
    assert!(start_over_due(&demo));
    start_over(demo.caller(), SHORT).unwrap();
}

/// Each step that stops short leaves the vault file and the lost PIN's slot as they were, and the
/// next try goes through. The one step that may have replaced the vault leaves a wallet the new PIN
/// opens after a restart.
#[test]
fn a_start_over_that_stops_leaves_the_vault_as_it_was() {
    type Break = fn(&Demo, &FakeStore);
    type Mend = fn(&Demo);
    let tmp = |demo: &Demo| {
        session_dir(demo)
            .join(dw_vault::VAULT_DIR)
            .join("vault.dwv.tmp")
    };
    let cases: [(&str, Break, Mend, bool); 8] = [
        (
            "cancelled",
            |_, s| s.script.lock().unwrap().push_back(Outcome::Cancel),
            |_| (),
            false,
        ),
        (
            "the seal is not kept",
            |_, s| {
                let full = DeviceStoreError::Failed("no space left".into());
                (s.bound_write_failures.lock().unwrap()).push_back(("dw-pin-".into(), full));
            },
            |_| (),
            false,
        ),
        (
            "the seal does not read back",
            |_, s| {
                let failed = DeviceStoreError::Failed("read".into());
                s.bound_failures
                    .lock()
                    .unwrap()
                    .push_back(("dw-pin-".into(), failed));
            },
            |_| (),
            false,
        ),
        (
            "the record of the phrases",
            |demo, _| std::fs::create_dir(backup_record(demo).with_extension("json.tmp")).unwrap(),
            |demo| std::fs::remove_dir(backup_record(demo).with_extension("json.tmp")).unwrap(),
            false,
        ),
        (
            "the old file is not copied",
            |demo, _| {
                let vault = session_dir(demo).join(dw_vault::VAULT_DIR);
                dw_vault::fault::arm(&vault, dw_vault::fault::Fault::KeepCopy);
            },
            |demo| {
                assert!(kept_vaults(demo).is_empty());
                demo.ok("close_network", json!({}));
                demo.open();
            },
            false,
        ),
        (
            "the app ends before the seal",
            |_, s| *s.stop_at_bound_write.lock().unwrap() = Some(2),
            |demo| {
                demo.ok("close_network", json!({}));
                demo.open();
            },
            false,
        ),
        ("the vault is not written", |_, _| (), |_| (), true),
        (
            "the vault is written and says it is not",
            |_, _| (),
            |_| (),
            true,
        ),
    ];
    for (at, (why, stop, mend, writes)) in cases.into_iter().enumerate() {
        let (store, clock) = (FakeStore::new(), FakeClock::new());
        let (demo, wallet, _) = locked_with_a_lost_key(&store, &clock);
        demo.behind_lock_gate();
        let landed = at == 7;
        // From the copy on, a vault write may have gone through: the next start tells.
        let kept_no_slot = at < 4;
        let before = (vault_file(&demo), pin_entries(&store).len());
        stop(&demo, &store);
        if landed {
            let vault = session_dir(&demo).join(dw_vault::VAULT_DIR);
            fail_vault_writes(&vault, &UNCLEAR_NEW);
        } else if writes {
            std::fs::create_dir(tmp(&demo)).unwrap();
        }
        start_over(demo.caller(), SHORT).expect_err(why);
        mend(&demo);
        if landed {
            assert_ne!(vault_file(&demo), before.0, "{why}");
        } else {
            assert_eq!(vault_file(&demo), before.0, "{why}");
        }
        if writes {
            let _ = std::fs::remove_dir(tmp(&demo));
            demo.ok("close_network", json!({}));
            demo.open();
        } else if kept_no_slot {
            assert_eq!(pin_entries(&store).len(), before.1, "{why}");
        }
        if landed {
            assert_eq!(unlock_pin(&demo, SHORT).expect(why)["state"], "unlocked");
        } else {
            assert!(start_over_due(&demo), "{why}");
            start_over(demo.caller(), SHORT).expect(why);
        }
        let status = demo.ok("lock_status", json!({}));
        assert_eq!(status["walletsWithSecrets"], json!([]), "{why}");
        // The dead entry of a vault that did land is left: its key is gone.
        if !landed {
            let entries = pin_entries(&store);
            assert_eq!(
                entries.len(),
                2,
                "{why}: a seal and its record, {entries:?}"
            );
        }
        let wallets = demo.ok("list_wallets", json!({}));
        assert_eq!(wallets[0]["walletId"], json!(wallet), "{why}");
    }
}

/// While the phone's prompt is up a phrase counts as backed up, or the vault opens: what was read
/// before it no longer holds.
#[test]
fn a_start_over_reads_everything_again_after_the_prompt() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, wallet, _) = locked_with_a_lost_key(&store, &clock);
    let (before, prompts) = (vault_file(&demo), store.prompt_count());
    let open = store.hold_prompt();
    let call = demo.caller();
    let state = demo.handle().state::<AppState>();
    std::thread::scope(|s| {
        let started = s.spawn(|| start_over(call, SHORT));
        eventually(|| store.prompt_count() > prompts);
        let limit = tauri::async_runtime::block_on(state.device.pin_limit());
        crate::phrase_backup::record(
            &session_dir(&demo),
            &wallet,
            crate::phrase_backup::PhraseBackup::Verified,
            &limit,
        )
        .unwrap();
        drop(limit);
        drop(open);
        let e = started.join().unwrap().unwrap_err();
        assert_eq!(code(&e), "app.restore_needed", "{e}");
    });
    assert_eq!(vault_file(&demo), before);
}

/// An open vault that holds nothing takes a new PIN when the phone loses its key: nothing in it needs
/// a phrase, and a wallet can be added again after it.
#[test]
fn an_empty_open_vault_takes_a_new_pin() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, _, mnemonic) = locked_with_a_lost_key(&store, &clock);
    start_over(demo.caller(), SHORT).unwrap();
    lose_new_pin_key(&store);
    assert!(new_pin_due(&demo));
    let e = import(&demo, &mnemonic).unwrap_err();
    assert_eq!(code(&e), "app.new_pin_needed", "{e}");
    replace_pin(demo.caller(), OTHER).unwrap();
    import(&demo, &mnemonic).unwrap();
}

/// While the biometric item still opens the wallet, nothing is lost.
#[test]
fn a_start_over_is_refused_while_the_biometric_opens_the_wallet() {
    let (store, clock) = (FakeStore::new(), FakeClock::new());
    let (demo, ..) = pin_wallet_backed_up(&store, &clock, false);
    unlock_pin(&demo, PIN).unwrap();
    demo.ok(
        "set_pin_biometric",
        json!({ "pin": PIN, "on": true, "prompt": prompt() }),
    );
    demo.ok("lock", json!({}));
    lose_pin_key(&store);
    let before = vault_file(&demo);
    assert!(!start_over_due(&demo));
    let e = start_over(demo.caller(), SHORT).unwrap_err();
    assert_eq!(code(&e), "app.pin_required", "{e}");
    assert_eq!(vault_file(&demo), before);
}
