//! What an event may write into the log file. The file is made to be sent to
//! other people, and the pinned wallet and Platform crates log a payment with
//! its payee, amount, address and transaction id, so an event's fields are
//! written by an allow-list ([`shown`]): a field it does not name reads
//! `amount_duffs=…`. Nothing an address, identity, key, hash or transaction id
//! could be is written either, whatever holds it, a message included: a tag
//! stands for it ([`tag`]). Nor is the block a payment is in ([`Heights`]), nor
//! an info line that only a payment brings, or that comes later or says more for
//! one: [`crate::FILE_LOG_FILTER`] names the sources whose info is written, and
//! [`told`] the lines of three of them.
//!
//! What can still be seen: when the app ran, what failed and when, a payment that
//! failed included, and during a scan how long each full batch of blocks (nine
//! days of the chain) took, which is longer where the wallets have more
//! payments. `DW_LOG` on stderr is not touched.

use std::fmt;
use std::hash::{BuildHasher as _, RandomState};
use std::sync::LazyLock;

use tracing::field::{Field, Visit};
use tracing_subscriber::field::RecordFields;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{FormatTime as _, SystemTime};
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

const HIDDEN: char = '…';

/// How a field's value is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    /// Words: as a message ([`mask`]).
    Text,
    /// A count, a height, a duration, a version: its digits stay.
    Number,
    /// Something of the user's that only an id names: its tags and nothing else.
    Id,
    Hidden,
}

#[rustfmt::skip]
const TEXT: &[&str] = &[
    "action", "arch", "attempted", "by", "cause", "code", "column", "command", "context", "detail",
    "dir", "e", "err", "error", "error_kind", "failure", "failure_message", "field", "file", "flow",
    "folder", "funding_type", "history_type", "host", "how", "kind", "mark", "network", "operation",
    "os", "outcome", "path", "peer", "phase", "pool_type", "prior_status", "probe", "reason",
    "refusal", "root", "sdk_network", "site", "stage", "status", "step", "table",
    "thread", "topic", "tracking_issue", "transition", "verdict", "what", "why", "write",
];

#[rustfmt::skip]
const NUMBER: &[&str] = &[
    "attempt", "attempts", "caught_up", "contacts", "drained", "entries", "errors", "exit", "found",
    "has_proof", "line", "matched", "max_retries", "on", "peers", "phases", "processed", "removed",
    "retry_count", "retryable", "rows", "running", "scanned", "scanned_to", "schema",
    "secs_since_progress", "stalled_for_secs", "still_queued", "timeout", "timeout_secs", "tip",
    "total", "transient", "version", "wallets",
];

/// Of [`NUMBER`], those whose long numbers are no height of a scan's.
const NO_HEIGHT: &[&str] = &["exit", "tip", "version"];

#[rustfmt::skip]
const ID: &[&str] = &[
    "activity_id", "conflicted_txid", "contact", "doc", "document", "from_identity", "id",
    "identity", "identity_id", "lock_txid", "our_identity", "out_point", "outpoint", "owner",
    "recipient", "sender", "to_contact", "transition_hash", "txid", "wallet", "wallet_id", "winner",
    "winning_txid",
];

fn shown(field: &str) -> Show {
    if TEXT.contains(&field) {
        Show::Text
    } else if NUMBER.contains(&field) || field.ends_with("_ms") || field.ends_with("height") {
        Show::Number
    } else if ID.contains(&field) {
        Show::Id
    } else {
        Show::Hidden
    }
}

/// The shortest run of letters and digits that can be an address, an
/// identity, a key, a hash or a transaction id.
const ID_MIN: usize = 25;
/// From here on a run is one whatever it is made of (a base58 address of 34
/// characters without a digit exists; a Rust name this long loses little).
const ID_SURE: usize = 32;
/// This many digits, and more, can be an amount in duffs.
const AMOUNT_DIGITS: usize = 4;
/// An error's code and a port have no more; a code sent to somebody has.
const CODE_DIGITS: usize = 5;
/// A height has this many on the networks people use; a count seldom.
const HEIGHT_DIGITS: usize = 6;
/// And this many are a card's, wherever they stand; a time in milliseconds has 13.
const CARD_DIGITS: usize = 14;
/// This many small numbers in brackets, and more, can be a key's bytes.
const BYTES_MIN: usize = 8;

/// Stands for an id: the same for the same one while the app runs, so its
/// lines can be read together; nobody can tell which it is, as the key is
/// made anew at every start and kept nowhere.
fn tag(id: &str) -> String {
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    format!("#{:06x}", KEY.hash_one(id) & 0xff_ffff)
}

fn run(text: &str, of: impl Fn(&u8) -> bool) -> usize {
    text.bytes().take_while(of).count()
}

fn is_id(word: &str) -> bool {
    word.len() >= ID_SURE || (word.len() >= ID_MIN && word.bytes().any(|b| b.is_ascii_digit()))
}

/// The length of a name as DashPay writes it (`alice.dash`) at the start of
/// `rest`; a host (`seed.dash.org`) is none.
fn dash_name(rest: &str) -> Option<usize> {
    let name = run(rest, |b| b.is_ascii_alphanumeric() || b"-_".contains(b));
    let after = rest[name..].strip_prefix(".dash")?;
    let mut next = after.bytes();
    let ends = match next.next() {
        Some(b'.') => !next.next().is_some_and(|b| b.is_ascii_alphanumeric()),
        next => !next.is_some_and(|b| b.is_ascii_alphanumeric()),
    };
    (name > 0 && ends).then_some(name)
}

/// The length of a list of [`BYTES_MIN`] small numbers and more (`[18, 52, …]`).
fn byte_list(rest: &str) -> Option<usize> {
    let inside =
        &rest.strip_prefix('[')?[..run(&rest[1..], |b| b.is_ascii_digit() || b", ".contains(b))];
    let closed = rest[1 + inside.len()..].starts_with(']');
    (closed && inside.split(',').count() >= BYTES_MIN).then_some(inside.len() + 2)
}

/// What error texts write before an amount without its unit, however small: a
/// token's (`required 500, actual 300`).
const AMOUNT_WORDS: [&str; 12] = [
    "actual",
    "amount",
    "available",
    "balance",
    "least",
    "mint",
    "needed",
    "offer",
    "price",
    "required",
    "requires",
    "supply",
];

/// And what they write right after one (`not enough funds: 3 available`).
const AFTER_AMOUNT: [&str; 2] = ["available", "needed"];

/// Whether what came `before` a number says it is an amount.
fn names_an_amount(before: &str) -> bool {
    let lead = before.strip_suffix("Some(").unwrap_or(before);
    let name = lead.trim_end_matches([' ', '=', ':']);
    let word = name.rsplit(|c: char| !c.is_ascii_alphabetic()).next();
    name.len() < lead.len()
        && word.is_some_and(|w| AMOUNT_WORDS.iter().any(|a| w.eq_ignore_ascii_case(a)))
}

/// The length of a number at the start of `rest`, and whether it may be an
/// amount or a card: with its unit, named as one before it, or long. An IP
/// address or a version is none.
fn number(rest: &str, before: &str, digits_stay: bool) -> (usize, bool) {
    let mut len = run(rest, |b| b.is_ascii_digit() || b".,".contains(b));
    // A range is two numbers.
    len = rest[..len].find("..").unwrap_or(len);
    len -= rest[..len].len() - rest[..len].trim_end_matches(['.', ',']).len();
    let digits = rest[..len].bytes().filter(|b| b.is_ascii_digit()).count();
    let unit = rest[len..].trim_start_matches([' ', '\u{a0}']);
    let unit = &unit[..run(unit, |b| b.is_ascii_alphabetic())];
    let of_money = ["dash", "tdash", "duff", "duffs", "credit", "credits"]
        .iter()
        .any(|u| unit.eq_ignore_ascii_case(u))
        // At the tip, one still open can be a payment's block.
        || rest[len..].starts_with(" request(s)");
    let dotted = rest[..len].matches('.').count() > 1;
    let amount = digits >= AMOUNT_DIGITS
        || names_an_amount(before)
        || AFTER_AMOUNT.iter().any(|w| unit.eq_ignore_ascii_case(w));
    (
        len,
        of_money || digits >= CARD_DIGITS || (!digits_stay && !dotted && amount),
    )
}

/// The length of a base64 value at the start of `rest`: a gRPC error's
/// metadata carries identities and balances so. A path is none: it has no
/// capital, small letter and digit in one part of it. Nor is a crash's frame
/// (`CoreFoundation+1234567`).
fn base64(rest: &str) -> Option<usize> {
    let len = run(rest, |b| b.is_ascii_alphanumeric() || b"+/".contains(b));
    let value = &rest[..len];
    let has = |of: fn(&u8) -> bool| value.bytes().any(|b| of(&b));
    let frame = value.split_once('+').is_some_and(|(binary, offset)| {
        offset.len() >= AMOUNT_DIGITS
            && offset.bytes().all(|b| b.is_ascii_digit())
            && !binary.bytes().any(|b| b.is_ascii_digit())
    });
    (len >= ID_MIN
        && !frame
        && has(u8::is_ascii_uppercase)
        && has(u8::is_ascii_lowercase)
        && has(u8::is_ascii_digit))
    .then(|| len + run(&rest[len..], |b| *b == b'=').min(2))
}

/// The length of what quotes hold at the start of `rest`: one word, as an
/// error quotes a name; a byte string (`b"\x12…"`); or the text a check of a
/// document's field is about (`"Alice Smith" is longer than 25 characters`).
/// `before` is what comes before it, so an apostrophe opens nothing; nor does
/// a quote that a space, a sign or nothing follows, which closes a longer text.
fn quoted(rest: &str, before: Option<char>) -> Option<usize> {
    if let Some(bytes) = rest.strip_prefix("b\"") {
        let mut escaped = false;
        let end = bytes.find(|c: char| {
            let ends = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            ends
        });
        return Some(end.map_or(rest.len(), |end| end + 3));
    }
    let open = rest.chars().next()?;
    let close = match open {
        '"' | '`' => open,
        '\'' if !before.is_some_and(char::is_alphanumeric) => open,
        '‘' => '’',
        '“' => '”',
        _ => return None,
    };
    let inside = &rest[open.len_utf8()..];
    let next = inside.chars().next()?;
    if next.is_whitespace() || next.is_ascii_punctuation() {
        return None;
    }
    let inside = &inside[..inside.find(close)?];
    let len = open.len_utf8() + inside.len() + close.len_utf8();
    let judged = [" is ", " does "]
        .iter()
        .any(|v| rest[len..].starts_with(v));
    (judged || !inside.contains(char::is_whitespace)).then_some(len)
}

/// The length of the name Platform's own texts write after `string `, given
/// what came `before` it (`index_values: [string dash, string alice]`).
fn platform_text(rest: &str, before: &str) -> Option<usize> {
    let lead = before.strip_suffix("string ")?.trim_end();
    let name = rest.find([',', ']', '}', ')']).unwrap_or(rest.len());
    (lead.ends_with(['[', ',', ':', '(']) && name > 0).then_some(name)
}

/// Whether `before` ends by naming the number after it as `what`.
fn names(before: &str, what: &str) -> bool {
    let name = before.trim_end_matches([' ', '=', ':', '(']);
    name.len() < before.len() && name.ends_with(what)
}

/// Whether the number at the start of `rest`, after `before`, is an error's
/// code or a port.
fn is_plain(before: &str, rest: &str) -> bool {
    let number = &rest[..run(rest, |b| b.is_ascii_digit() || b".,".contains(b))];
    let digits = number.bytes().filter(u8::is_ascii_digit).count();
    let port = before
        .strip_suffix(':')
        .is_some_and(|host| host.ends_with(|c: char| c.is_ascii_digit() || c == ']'));
    digits <= CODE_DIGITS && (port || names(before, "code"))
}

/// How much of a block's height is written. Which block holds a payment of the
/// wallet's stays out, and so does where a scan starts, which can be the height
/// a contact request names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Heights {
    /// The chain's own: headers, ChainLocks, masternode lists.
    Whole,
    /// Without the last four digits (`258…`): how far a scan is.
    Coarse,
    Hidden,
}

/// How a text's numbers are written.
#[derive(Clone, Copy)]
struct Numbers {
    /// Its numbers are heights, counts or versions: only an amount with its
    /// unit goes.
    digits_stay: bool,
    /// A number of [`HEIGHT_DIGITS`] and more is a height without its name.
    long_is_height: bool,
    heights: Heights,
}

impl Numbers {
    const JUDGED: Self = Self {
        digits_stay: false,
        long_is_height: false,
        heights: Heights::Coarse,
    };
    const STAY: Self = Self {
        digits_stay: true,
        ..Self::JUDGED
    };

    /// Those of `target`'s events.
    fn of(target: &str) -> Self {
        let within = |targets: &[&str]| targets.iter().any(|t| target.starts_with(t));
        let sync = within(&["dash_spv::sync"]);
        Self {
            // The sync's own messages: heights and counts.
            digits_stay: sync,
            long_is_height: sync,
            heights: if within(&[
                "dash_spv::sync::block_headers",
                "dash_spv::sync::chainlock",
                "dash_spv::sync::masternodes",
            ]) {
                Heights::Whole
            } else if within(&[
                "dash_spv::sync::blocks",
                "platform_wallet::wallet::asset_lock",
                "dash_sdk::platform::transition::asset_lock_submission",
            ]) {
                Heights::Hidden
            } else {
                Heights::Coarse
            },
        }
    }

    /// `number`, its heights as they may be written; `named`: the text calls
    /// it one.
    fn write(self, number: &str, named: bool) -> String {
        let mut out = String::with_capacity(number.len());
        for part in number.split_inclusive(|c: char| !c.is_ascii_digit()) {
            let digits = run(part, u8::is_ascii_digit);
            let height = named || (self.long_is_height && digits >= HEIGHT_DIGITS);
            if digits == 0 || !height || self.heights == Heights::Whole {
                out.push_str(part);
                continue;
            }
            if self.heights == Heights::Coarse {
                out.push_str(&part[..digits.saturating_sub(4)]);
            }
            out.push(HIDDEN);
            out.push_str(&part[digits..]);
        }
        out
    }
}

/// `text` without a link and all that follows it, an id, a key's bytes, a name
/// an error quotes or an amount.
fn mask(text: &str, numbers: Numbers) -> String {
    // First, as what marks a link may be masked below.
    let text = &*dw_uri::redact::redact_links(text);
    // A gRPC status ends in the server's metadata.
    let (text, cut) = match text.find("metadata: ") {
        Some(at) => (&text[..at], "metadata: …"),
        None => (text, ""),
    };
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let (before, rest) = text.split_at(at);
        let word = run(rest, u8::is_ascii_alphanumeric);
        let in_base64 = rest[word..].starts_with(['+', '/', '=']) && base64(rest).is_some();
        let (taken, put) = if is_id(&rest[..word]) && !in_base64 {
            (word, tag(&rest[..word]))
        } else if let Some(value) = base64(rest)
            .or_else(|| quoted(rest, before.chars().next_back()))
            .or_else(|| platform_text(rest, before))
        {
            (value, HIDDEN.to_string())
        } else if let Some(name) = dash_name(rest) {
            (name, HIDDEN.to_string())
        } else if let Some(list) = byte_list(rest) {
            (list, format!("[{HIDDEN}]"))
        } else if c.is_ascii_digit() {
            let height = names(before, "height");
            let stays = numbers.digits_stay || height || is_plain(before, rest);
            let (len, amount) = number(rest, before, stays);
            let len = len.max(1);
            let kept = if amount {
                HIDDEN.to_string()
            } else {
                numbers.write(&rest[..len], height)
            };
            (len, kept)
        } else {
            let len = word.max(c.len_utf8());
            (len, rest[..len].to_owned())
        };
        out.push_str(&put);
        at += taken;
    }
    out + cut
}

/// The value of a field: one quoted whole is a `Debug` text (`code="busy"`),
/// not a name in one. A path under the user's home does not name the user.
fn mask_value(value: &str, numbers: Numbers) -> String {
    static HOMES: LazyLock<Vec<String>> = LazyLock::new(|| {
        ["HOME", "USERPROFILE"]
            .into_iter()
            .filter_map(|name| std::env::var(name).ok())
            .filter(|home| home.len() > 1)
            // As a `Debug` text writes it, too.
            .flat_map(|home| [home.replace('\\', "\\\\"), home])
            .collect()
    });
    let mut value = value.to_owned();
    for home in &*HOMES {
        value = value.replace(home.as_str(), "~");
    }
    match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inside) if !inside.contains('"') => {
            format!("\"{}\"", mask(inside, numbers))
        }
        _ => mask(&value, numbers),
    }
}

/// The tags of the ids in `text`, and nothing else of it.
fn tags(text: &str) -> String {
    let tags: Vec<_> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| is_id(word))
        .map(tag)
        .collect();
    if tags.is_empty() {
        HIDDEN.to_string()
    } else {
        tags.join(",")
    }
}

struct Fields<'w> {
    out: Writer<'w>,
    numbers: Numbers,
    first: bool,
    result: fmt::Result,
}

impl Fields<'_> {
    fn put(&mut self, field: &Field, value: &str, number: bool) {
        let name = field.name();
        // tracing-log's own (`log.target`).
        if self.result.is_err() || name.starts_with("log.") {
            return;
        }
        let no_height = NO_HEIGHT.contains(&name) || name.ends_with("_ms");
        let value = match shown(name) {
            _ if name == "message" => mask_value(value, self.numbers),
            Show::Text if !number => mask_value(value, self.numbers),
            Show::Text | Show::Number => mask(
                value,
                Numbers {
                    long_is_height: !no_height,
                    heights: self.numbers.heights,
                    ..Numbers::STAY
                },
            ),
            Show::Id => tags(value),
            Show::Hidden => HIDDEN.to_string(),
        };
        let space = if std::mem::take(&mut self.first) {
            ""
        } else {
            " "
        };
        self.result = if name == "message" {
            write!(self.out, "{space}{value}")
        } else {
            write!(self.out, "{space}{name}={value}")
        };
    }
}

impl Visit for Fields<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, &format!("{value:?}"), false);
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, value, false);
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.put(field, &value.to_string(), true);
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.put(field, &value.to_string(), true);
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.put(field, &value.to_string(), true);
    }
}

/// The blocks dash-spv scans in one batch.
const FULL_BATCH: u32 = 5_000;

/// Warnings of the engine and the wallet library that an ordinary payment
/// brings too: what it sent is not proved yet, is recorded or sent again. What
/// fails is another line.
const ORDINARY: &[&str] = &[
    "a lock's apply may have executed",
    "a lock's apply was answered already consumed",
    "a recover may have executed",
    "a second unknown payment to a locked contact",
    "a shield lock's apply unproved",
    "a shield's apply may have executed",
    "a shielded spend's result is unconfirmed",
    "load: broadcast transport not ready",
    "load: re-dispatch was not sent",
    "load: transport refused the send",
    "mempool tx produced gap-limit derivations",
    "CoinJoin funding transaction outcome unknown",
    "Platform reports a top-up's lock taken",
    "Platform's unproved",
    "registration started past unknown fundings",
    "retrying a registration lock's record",
    "retrying the lock's record",
    "saved InstantSend lock has no record or mark yet",
    "the balance moved by more than this write",
];

/// What only the answer to something sent to Platform holds. The SDK and its
/// client log it with a try that failed, also where the next one went well. In
/// small letters.
const OF_A_SEND: &[&str] = &[
    "possibly_accepted: true",
    "alreadyexists",
    "state transition",
    "statetransition",
];

/// Whether the info `message` of `target` is written. The filters' and the
/// bring-up's sources also tell of single payments: how many of a batch's
/// blocks match, that a block brought new scripts, when a caught-up wallet is
/// done with one, which at the tip is a batch of its own.
fn told(target: &str, message: &str) -> bool {
    let begins = |with: &[&str]| with.iter().any(|w| message.starts_with(w));
    if target.starts_with("dash_spv::sync::filters") {
        let batch = message.strip_prefix("Committed batch ").and_then(|b| {
            let (from, to) = b.split(',').next()?.split_once('-')?;
            to.parse::<u32>().ok()?.checked_sub(from.parse().ok()?)
        });
        batch.is_some_and(|more| more + 1 >= FULL_BATCH)
            || begins(&[
                "Starting filter download",
                "Loading stored filters",
                "FiltersManager: wallet at height",
                "Wallet synced_height",
            ])
    } else if target.starts_with("dash_spv::sync::sync_coordinator") {
        !begins(&["Initial sync progress", "Sync complete in"])
    } else if target.starts_with("dw_engine::platform::bringup") {
        begins(&[
            "DashPay bring-up finished",
            "the contact accounts are built",
        ])
    } else {
        true
    }
}

/// An event as it was logged: its message, and all its fields say.
#[derive(Default)]
struct Raw {
    message: String,
    all: String,
}

impl Visit for Raw {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let value = format!("{value:?}");
        self.all.push_str(&value);
        if field.name() == "message" {
            self.message = value;
        }
    }
}

impl Raw {
    /// Whether an event of `level` and `target` is written, the filter apart.
    fn is_written(&self, level: tracing::Level, target: &str) -> bool {
        let platforms = ["dash_sdk", "rs_dapi_client"];
        let of_a_send = || {
            platforms.iter().any(|p| target.starts_with(p)) && {
                let all = self.all.to_ascii_lowercase();
                OF_A_SEND.iter().any(|w| all.contains(w))
            }
        };
        match level {
            tracing::Level::INFO => told(target, &self.message),
            tracing::Level::WARN => {
                !ORDINARY.iter().any(|w| self.message.starts_with(w)) && !of_a_send()
            }
            tracing::Level::ERROR => !of_a_send(),
            // Only `DW_LOG` asks for these.
            _ => true,
        }
    }
}

/// The log file's line: time, level, target, then the event's message and
/// fields. No span: its fields are another crate's too.
pub(crate) struct LogLine;

impl<S, N> FormatEvent<S, N> for LogLine
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        _: &FmtContext<'_, S, N>,
        mut out: Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let mut raw = Raw::default();
        event.record(&mut raw);
        if !raw.is_written(*meta.level(), meta.target()) {
            return Ok(());
        }
        SystemTime.format_time(&mut out)?;
        write!(out, " {:>5} {}: ", meta.level(), meta.target())?;
        let mut fields = Fields {
            out: out.by_ref(),
            numbers: Numbers::of(meta.target()),
            first: true,
            result: Ok(()),
        };
        event.record(&mut fields);
        fields.result?;
        out.write_char('\n')
    }
}

/// Spans' fields are kept nowhere.
pub(crate) struct NoFields;

impl<'w> FormatFields<'w> for NoFields {
    fn format_fields<R: RecordFields>(&self, _: Writer<'w>, _: R) -> fmt::Result {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::layer::SubscriberExt as _;

    const TXID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ADDRESS: &str = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
    const NO_DIGIT: &str = "yMsgnHaxKGabcndbqdimrZbGdKgrmGttAV";
    const PLATFORM: &str = "tdash1kfxturepxatfrmaddrqqqqqqqqqqqqqqqqqqqqq";
    const PAYER: &str = "US517G5965aydkZ46HS38QLi7UQiSojurfbQfKCELFx";
    const PAYEE: &str = "8fixtureXdentityYdBase58xxxxxxxxxxxxxxxxxxxx";

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The lines `log` writes, each from its level on.
    fn lines(log: impl FnOnce()) -> Vec<String> {
        lines_of("trace", log)
    }

    /// Those the log file keeps.
    pub(crate) fn kept(log: impl FnOnce()) -> Vec<String> {
        lines_of(crate::FILE_LOG_FILTER, log)
    }

    fn lines_of(filter: &str, log: impl FnOnce()) -> Vec<String> {
        use tracing_subscriber::{EnvFilter, Layer as _};
        let sink = Sink::default();
        let to = sink.clone();
        let layer = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .event_format(LogLine)
            .fmt_fields(NoFields)
            .with_writer(move || to.clone())
            .with_filter(EnvFilter::new(filter));
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layer), log);
        let text = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        text.lines()
            .map(|line| line.split_once(' ').unwrap().1.trim_start().to_owned())
            .collect()
    }

    /// A command refused because the wallet is locked is not named, as nothing
    /// failed; one that did fail is.
    #[test]
    fn what_a_locked_wallet_refuses_is_not_named() {
        use crate::error::{AppError, ErrorData, VaultCode};
        let locked = || AppError::new(VaultCode::Locked, "the wallet is locked");
        let log = |e: AppError| kept(|| crate::ipc::log_failure("a_command_only_here", &e));
        assert!(log(locked().with(ErrorData::LockGate)).is_empty());
        assert_eq!(log(locked()).len(), 1);
    }

    /// The events of platform-wallet and key-wallet that say who was paid and
    /// how much, with their fields as those crates write them.
    #[test]
    fn a_payments_events_keep_nothing_of_the_payment() {
        let amount_duffs = 42_429_871u64;
        let credits = 42_429_871_000u64;
        let (txid, from, to) = (TXID, PAYER, PAYEE);
        let logged = lines(|| {
            const P: &str = "platform_wallet::wallet::identity::network::payments";
            const S: &str = "platform_wallet::wallet::shielded::operations";
            tracing::info!(target: P, from_identity = %from, to_contact = %to, amount_duffs, %txid, payment_address = %ADDRESS, "DashPay payment broadcast");
            tracing::info!(target: P, owner = %from, contact = %to, %txid, amount_duffs, context = ?Some(3), "Recording incoming DashPay payment");
            tracing::info!(target: P, owner = %from, contact = %to, %txid, amount_duffs, status = ?"Sent", "Recording reconstructed sent DashPay payment");
            tracing::info!(target: S, account = 0, credits, fee = 4_242_987u64, inputs = 2, total_input = credits, identity = %from, "IdentityTopUpFromShieldedPool");
            tracing::info!(target: "key_wallet::transaction_checking::wallet_checker", %txid, context = %"mempool", net_change = %"-0.42429871 DASH", received = %"0.42429871 DASH", sent = %"0.42429871 DASH", "New wallet transaction detected");
            tracing::info!(target: "platform_wallet::wallet::identity::network::contact_requests", sender = %from, recipient = %to, account_reference = 42_429_871u32, "contact request already on Platform; adopting it instead of sending another");
            tracing::warn!(target: "platform_wallet::wallet::identity::network::dpns_marketplace", identity = %from, name = "plantedcontact", "DPNS departed-name lookup failed; retaining local state for retry: plantedcontact.dash");
            tracing::warn!(target: "platform_wallet::wallet::platform_addresses::transfer", target_amount = credits, "[ReduceOutput(0)] output 0 ({credits} credits) is within 2x of the static estimated fee ({} credits)", 42);
            tracing::info!(target: "platform_wallet::wallet::asset_lock::sync::proof", "Building ChainLock proof for tx {txid} (height={}, SPV-verified locally)", 2_580_770);
            tracing::info!(target: "dash_spv::client::event_handler", "WalletEvent: TransactionDetected(txid={txid}, context=mempool, balance=Confirmed: 0.42429871 DASH, Unconfirmed: 0 DASH, Total: 0.42429871 DASH, account_balances=[Standard=>0.42429871 DASH], derived=1, locked=0)");
        });
        assert_eq!(logged.len(), 10);
        for line in &logged {
            for planted in [
                TXID,
                ADDRESS,
                PAYER,
                PAYEE,
                "42429",
                "424298",
                "plantedcontact",
            ] {
                assert!(!line.contains(planted), "{planted} in {line}");
            }
            for ends in [&TXID[..8], &ADDRESS[..4], &PAYER[..4], &PAYEE[..4]] {
                assert!(!line.contains(ends), "{ends} in {line}");
            }
        }
        let [tx, payer, payee] = [TXID, PAYER, PAYEE].map(tag);
        assert_eq!(
            logged[0],
            format!(
                "INFO platform_wallet::wallet::identity::network::payments: DashPay payment broadcast from_identity={payer} to_contact={payee} amount_duffs=… txid={tx} payment_address=…"
            )
        );
        assert!(logged[5].ends_with("account_reference=…"), "{}", logged[5]);
        assert!(logged[6].contains("for retry: ….dash"), "{}", logged[6]);
        assert!(
            logged[7].contains(
                "output 0 (… credits) is within 2x of the static estimated fee (… credits)"
            ),
            "{}",
            logged[7]
        );
    }

    #[test]
    fn what_support_reads_stays() {
        let logged = lines(|| {
            tracing::info!(target: "dash_spv::sync::filters::manager", "Committed batch {}-{}, committed_height now {}", 2_575_000, 2_579_999, 2_580_000);
            tracing::info!(target: "dash_spv::network::manager", "peer disconnected: {} | {} peers remaining", "203.0.113.7:9999", 3);
            tracing::info!(target: "dw_app::bridge", network = %"mainnet", running = true, tip = ?Some(2_580_770), phases = %"Filters 101000/2580770", "sync");
            tracing::info!(target: "dw_app", version = "1.0.0-dev.5712.g1a2b3c4", os = "ios", "DashPay started");
            tracing::warn!(target: "dw_app::bridge", code = ?"DapiTimeout", detail = %"server 203.0.113.7:1443 answered 503 in 5 s", "notice");
            tracing::warn!(target: "dw_app::shell::mobile", exit = %"reason=crash stack=CoreFoundation+1234567 FrontBoardServices+123456 DashPay+42", "an earlier run ended");
            tracing::error!(target: "dw_app", thread = "dw-engine", file = "crates/dw-engine/src/engine.rs", line = 2062, "panicked: no entry");
        });
        for (line, end) in logged.iter().zip([
            "Committed batch 257…-257…, committed_height now 258…",
            "peer disconnected: 203.0.113.7:9999 | 3 peers remaining",
            "sync network=mainnet running=true tip=Some(2580770) phases=Filters 10…/258…",
            "DashPay started version=1.0.0-dev.5712.g1a2b3c4 os=ios",
            "notice code=\"DapiTimeout\" detail=server 203.0.113.7:1443 answered 503 in 5 s",
            "an earlier run ended exit=reason=crash stack=CoreFoundation+1234567 FrontBoardServices+123456 DashPay+42",
            "panicked: no entry thread=dw-engine file=crates/dw-engine/src/engine.rs line=2062",
        ]) {
            assert!(line.ends_with(end), "{line:?} does not end with {end:?}");
        }
    }

    /// Lines of dash-spv, platform-wallet and the SDK, as those crates write
    /// them: the block a payment is in, a contact request's own height as a
    /// scan's start, and the chain's heights.
    #[test]
    fn a_height_of_the_wallets_own_stays_out() {
        const F: &str = "dash_spv::sync::filters::manager";
        const P: &str = "platform_wallet::wallet::asset_lock::sync::proof";
        let height = 2_580_770u32;
        let logged = lines(|| {
            tracing::warn!(target: "dash_spv::sync::blocks::manager", "Found {} relevant transactions ({} new, {} existing) {} at height {}, new scripts: {}", 1, 1, 0, TXID, height, 12);
            tracing::info!(target: P, outpoint = %TXID, height, "ChainLock wait: funding tx inclusion verified against the SPV header at height {height}");
            tracing::info!(target: P, "ChainLock wait for tx {} resolved from the record's own height ({}), checked against the SPV header chain", TXID, height);
            tracing::warn!(target: "dash_sdk::platform::transition::asset_lock_submission", "Platform rejected ChainLock proof: CL height too low (proof claimed height={}, Platform tip={}, attempt {})", height, height - 1, 2);
            tracing::warn!(target: F, "batch {}-{} asked for again", height, height);
            tracing::info!(target: F, "Starting filter download (scan_start={}, download_start={}, stored_filters_tip={}, target={})", height, height, 0, 2_593_147);
            tracing::warn!(target: F, "heights {}..{} will never be scanned", height, height + 1);
            tracing::info!(target: "platform_wallet::manager::accessors", from_height = height, "SPV rescan: rewound wallet synced_height to arm a filter rescan");
            tracing::warn!(target: "dw_engine::platform", error = %"Asset Lock proof core chain height 2580770 is higher than the current consensus core height 2580769.", "refused");
            tracing::warn!(target: "dw_engine::platform::bringup", wallet_id = %TXID, floor = height, "DIP-15 rescan scheduled for new contact accounts");
            tracing::warn!(target: "dw_engine::replay_record", value = "2580770:2593147", "unreadable replay record: spends wait for a rescan from the birth height");
            tracing::warn!(target: "dw_engine::events", wallet = %TXID, height, regained = 1, removed = 2, "applied a fork truncation no event announced");
            tracing::info!(target: "dash_spv::sync::chainlock::manager", "ChainLock signature verified for height {}", height);
            tracing::info!(target: "dash_spv::sync::masternodes::manager", cycle_height = height, "Mining window missed");
        });
        for (line, end) in logged.iter().zip([
            &*format!(
                "Found 1 relevant transactions (1 new, 0 existing) {} at height …, new scripts: 12",
                tag(TXID)
            ),
            &format!(
                "verified against the SPV header at height … outpoint={} height=…",
                tag(TXID)
            ),
            "resolved from the record's own height (…), checked against the SPV header chain",
            "(proof claimed height=…, Platform tip=…, attempt 2)",
            "batch 258…-258… asked for again",
            "(scan_start=258…, download_start=258…, stored_filters_tip=0, target=259…)",
            "heights 258…..258… will never be scanned",
            "to arm a filter rescan from_height=258…",
            "core chain height 258… is higher than the current consensus core height 258….",
            "floor=…",
            "birth height value=…",
            "height=258… regained=… removed=2",
            "ChainLock signature verified for height 2580770",
            "Mining window missed cycle_height=2580770",
        ]) {
            assert!(line.ends_with(end), "{line:?} does not end with {end:?}");
        }
        assert_eq!(logged.len(), 14);
    }

    /// A line added later, here or in a pinned crate, keeps to the rule too:
    /// only a target named here may write a block's whole height. Add one only
    /// if its heights say nothing of a wallet, a payment, a contact or a scan.
    #[test]
    fn only_the_chains_own_lines_write_a_whole_height() {
        const H: u32 = 2_580_770;
        macro_rules! whole {
            ($($target:literal)*) => {[$((
                $target,
                lines(|| {
                    tracing::info!(target: $target, height = H, "a");
                    tracing::info!(target: $target, from_height = ?Some(H), scanned_to = H, found = H, detail = H, floor = H, "b");
                    tracing::info!(target: $target, "block at height {H}, scan {H}-{H}, {H}..{H}, height={H} ({H})");
                    tracing::info!(target: $target, "heights 999999..{H} and {H}..={H}");
                    tracing::warn!(target: $target, error = %format!("no filter at height {H} of {H}"), "c");
                })
                .iter()
                .any(|line| line.contains("2580")),
            )),*]};
        }
        let whole = whole!(
            "dash_spv" "dash_spv::client::lifecycle" "dash_spv::network"
            "dash_spv::storage" "dash_spv::sync" "dash_spv::sync::block_headers"
            "dash_spv::sync::blocks" "dash_spv::sync::chainlock"
            "dash_spv::sync::filter_headers" "dash_spv::sync::filters"
            "dash_spv::sync::masternodes" "dash_spv::sync::mempool"
            "dash_spv::sync::sync_coordinator" "dash_sdk::platform" "key_wallet"
            "key_wallet_manager" "platform_wallet" "platform_wallet::manager"
            "platform_wallet::wallet::asset_lock" "platform_wallet::wallet::identity"
            "platform_wallet::wallet::shielded" "platform_wallet_storage"
            "dw_app" "dw_engine" "dw_coinjoin" "a_crate_added_later"
        );
        let whole: Vec<_> = whole.iter().filter(|(_, w)| *w).map(|(t, _)| *t).collect();
        assert_eq!(
            whole,
            [
                "dash_spv::sync::block_headers",
                "dash_spv::sync::chainlock",
                "dash_spv::sync::masternodes",
            ]
        );
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Block {
        Without,
        Received,
        Sent,
    }

    /// What dash-spv, the wallet crates and the engine log for one block at the
    /// tip, as they write it: with nothing of the wallet's in it, with a payment
    /// received, and with one sent before. The file says the same of all three.
    /// `sync`: what the app itself says of the sync meanwhile.
    pub(crate) fn a_block(of: Block, sync: impl Fn(Block)) -> Vec<String> {
        const H: u32 = 2_593_148;
        const FILTERS: &str = "dash_spv::sync::filters::manager";
        const MEMPOOL: &str = "dash_spv::sync::mempool::manager";
        const PAYMENTS: &str = "platform_wallet::wallet::identity::network::payments";
        const CHECKER: &str = "key_wallet::transaction_checking::wallet_checker";
        kept(|| {
            if of == Block::Sent {
                tracing::info!(target: MEMPOOL, "Broadcast {} to {}/{} peers ({} withheld for acceptance detection)", TXID, 6, 8, 2);
                tracing::info!(target: "platform_wallet::broadcaster", txid = %TXID, relayed_by = 2, "SPV broadcast accepted by the network");
                tracing::warn!(target: MEMPOOL, "Broadcast {} deferred: no connected peers", TXID);
                tracing::warn!(target: "platform_wallet::wallet::asset_lock::sync::proof", outpoint = %TXID, "ChainLock wait: DAPI does not know the funding tx");
                tracing::warn!(target: "dw_engine::platform::shielded_pool", operation = "send", activity_id = %TXID, "a shielded spend's result is unconfirmed; it stays pending and the library re-sends its signed transition");
                tracing::info!(target: PAYMENTS, from_identity = %PAYER, to_contact = %PAYEE, amount_duffs = 5_000_000u64, txid = %TXID, payment_address = %ADDRESS, "DashPay payment broadcast");
            }
            if of != Block::Without {
                tracing::info!(target: MEMPOOL, "Wallet-relevant mempool transaction: {}", TXID);
                tracing::info!(target: CHECKER, txid = %TXID, context = %"mempool", "New wallet transaction detected");
                tracing::info!(target: "dash_spv::sync::mempool::sync_manager", "Wallet monitored set changed, rebuilding bloom filter");
                tracing::info!(target: "dash_spv::validation::instantlock", "IS lock {} verified by quorum {} (index {})", TXID, TXID, 6);
            }
            tracing::info!(target: "dash_spv::sync::block_headers::manager", "New block announced via inv: {}", TXID);
            tracing::info!(target: FILTERS, "Creating lookahead batch {}-{} (active_batches={})", H, H, 0);
            tracing::info!(target: "dash_spv::sync::filters::pipeline", "Filter batch {}-{} complete ({} filters)", H, H, 1);
            tracing::info!(target: FILTERS, "Batch {}-{}: found {} matching blocks across {} behind wallets", H, H, u8::from(of != Block::Without), 1);
            if of != Block::Without {
                tracing::info!(target: "dash_spv::sync::blocks::manager", "Found {} relevant transactions ({} new, {} existing) {} at height {}, new scripts: {}", 1, 0, 1, TXID, H, 1);
                tracing::info!(target: FILTERS, "Rescan filters ({}-{}) for new scripts across {} wallets", H, H, 1);
                tracing::info!(target: FILTERS, "Rescan found {} additional blocks", 0);
                tracing::info!(target: PAYMENTS, owner = %PAYEE, contact = %PAYER, txid = %TXID, amount_duffs = 5_000_000u64, "Recording incoming DashPay payment");
                tracing::info!(target: "dash_spv::sync::blocks::manager", "Block sync complete, processed {} blocks", 1);
            }
            tracing::info!(target: FILTERS, "Committed batch {}-{}, committed_height now {}", H, H, H);
            sync(of);
            tracing::info!(target: FILTERS, "Filter sync complete at height {}", H);
            tracing::info!(target: "dash_spv::sync::sync_coordinator", "Sync complete in {:.2}s (cycle {})", if of == Block::Without { 0.04 } else { 0.91 }, 7);
            tracing::info!(target: "dash_spv::sync::chainlock::manager", "Processing ChainLock for height {} hash {}", H, TXID);
        })
    }

    #[test]
    fn a_block_with_a_payment_leaves_the_lines_of_one_without() {
        const H: u32 = 2_593_148;
        let block = |of| a_block(of, |_| ());
        let without = block(Block::Without);
        assert_eq!(
            without,
            [
                format!(
                    "INFO dash_spv::sync::block_headers::manager: New block announced via inv: {}",
                    tag(TXID)
                ),
                format!(
                    "INFO dash_spv::sync::chainlock::manager: Processing ChainLock for height {H} hash {}",
                    tag(TXID)
                ),
            ]
        );
        assert_eq!(block(Block::Received), without);
        assert_eq!(block(Block::Sent), without);
    }

    /// Info is written by the sources named in the filter alone: one that is
    /// not, a crate added later too, writes its warnings only.
    #[test]
    fn a_source_nobody_named_writes_only_what_went_wrong() {
        macro_rules! quiet {
            ($($target:literal)*) => {$(
                let written = kept(|| {
                    tracing::info!(target: $target, "went well");
                    tracing::warn!(target: $target, "went wrong");
                });
                assert_eq!(written, [concat!("WARN ", $target, ": went wrong")]);
            )*};
        }
        quiet!(
            "a_crate_added_later" "a_crate_added_later::and_its_module"
            "dash_sdk::platform::address_sync" "dash_spv::client::event_handler" "dash_spv::sync::blocks::manager" "dash_spv::a_module_added_later"
            "dash_spv::sync::filters::a_module_added_later"
            "dash_spv::sync::instantsend::manager" "dw_coinjoin" "dw_engine::a_module_added_later" "dw_engine::coinjoin"
            "dw_engine::events" "dw_engine::platform::bringup"
            "dw_engine::platform::shielded_pool" "dw_engine::platform::topup"
            "dw_engine::send::route" "dw_engine::session" "dw_engine::tx_actions"
            "key_wallet::managed_account" "key_wallet_manager"
            "platform_wallet::changeset::core_bridge"
            "platform_wallet::wallet::shielded::sync"
        );
    }

    /// A payment that failed is written, and nothing says that one went well.
    #[test]
    fn what_failed_stays() {
        let kept = kept(|| {
            tracing::info!(target: "dw_app::ipc", command = "send_prepared", code = "send.broadcast_rejected", "command failed");
            tracing::error!(target: "platform_wallet::wallet::asset_lock::sync::recovery", "the row was not stored");
            tracing::warn!(target: "dw_engine::platform::topup", error = %"timed out", "a top-up's apply failed; the lock stays tracked");
            tracing::warn!(target: "rs_dapi_client::dapi_client", error = %"ExecutionError { possibly_accepted: false, inner: Transport(Unavailable) }", "retrying error with sleeping 0.5 secs");
            tracing::info!(target: "dash_spv::network", "peer disconnected: {} | {} peers remaining | {} request(s) re-queued", "203.0.113.7:9999", 7, 1);
        });
        assert_eq!(kept.len(), 5, "{kept:?}");
        assert!(
            kept[4].ends_with("| 7 peers remaining | … request(s) re-queued"),
            "{}",
            kept[4]
        );
    }

    /// Warnings and errors that payments which went well bring too.
    #[test]
    fn what_an_ordinary_payment_warns_of_is_left_out() {
        let kept = kept(|| {
            const REGISTRATION: &str = "platform_wallet::wallet::identity::network::registration";
            tracing::warn!(target: "dw_engine::platform::topup", outpoint = %TXID, "Platform reports a top-up's lock taken, unproved; it stays pending");
            tracing::warn!(target: REGISTRATION, "IS-lock did not propagate within 300s for funded identity top-up (tx {}), falling back to ChainLock proof", TXID);
            tracing::warn!(target: "platform_wallet::manager::load", pending = 1, "load: broadcast transport not ready; leaving unconfirmed sends for the next launch");
            tracing::warn!(target: "rs_dapi_client::dapi_client", error = %"ExecutionError { possibly_accepted: true, inner: Transport(Unavailable) }", "retrying error with sleeping 0.5 secs");
            tracing::error!(target: "rs_dapi_client::dapi_client", error = %"Status { code: AlreadyExists }", "request failed");
            tracing::warn!(target: "dash_sdk::sync", error = %"State Transition already in mempool", "retrying request");
            tracing::warn!(target: "dash_spv::client::transactions", "Sync event stream lagged by {} while awaiting broadcast result", 3);
            tracing::warn!(target: "key_wallet_manager::process_block", leftover = 1, "mempool tx produced gap-limit derivations not covered by any emitted TransactionDetected record; ignoring");
        });
        assert_eq!(kept, [""; 0]);
    }

    /// What is left of a scan: where it starts and each full batch, never how
    /// many of its blocks match.
    #[test]
    fn a_scan_says_its_start_and_its_full_batches() {
        const F: &str = "dash_spv::sync::filters::manager";
        let kept = kept(|| {
            for _launch in 0..2 {
                tracing::info!(target: F, "Starting filter download (scan_start={}, download_start={}, stored_filters_tip={}, target={})", 2_575_000, 2_575_000, 0, 2_580_770);
            }
            tracing::info!(target: F, "Batch {}-{}: found {} matching blocks across {} behind wallets", 2_575_000, 2_579_999, 31, 1);
            tracing::info!(target: F, "Committed batch {}-{}, committed_height now {}", 2_575_000, 2_579_999, 2_579_999);
            tracing::info!(target: F, "Committed batch {}-{}, committed_height now {}", 2_580_000, 2_580_770, 2_580_770);
            tracing::info!(target: "dw_engine::platform::bringup", status = "ready", elapsed_ms = 812u64, "DashPay bring-up finished");
            tracing::info!(target: "dw_engine::platform::bringup", scanned = 3, "a move's background shielded refresh ended");
        });
        assert_eq!(kept.len(), 4, "{kept:?}");
        assert!(kept[0].contains("scan_start=257…"), "{}", kept[0]);
        assert_eq!(
            kept[0], kept[1],
            "a scan that starts over at each launch shows"
        );
        assert!(
            kept[2].ends_with("Committed batch 257…-257…, committed_height now 257…"),
            "{}",
            kept[2]
        );
        assert!(kept[3].contains("DashPay bring-up finished"), "{}", kept[3]);
    }

    /// The pinned crates name transactions, addresses and blocks at debug.
    #[test]
    fn the_file_keeps_nothing_below_info() {
        for directive in crate::FILE_LOG_FILTER.split(',') {
            let level = directive.rsplit('=').next().unwrap();
            assert!(["info", "warn", "error"].contains(&level), "{directive}");
        }
    }

    /// Texts the SDK, the wallet crate and Platform itself put in errors.
    #[test]
    fn an_error_keeps_no_name_and_no_metadata() {
        for (text, masked) in [
            (
                "name registration failed: Failed to register DPNS name 'alice': already exists",
                "name registration failed: Failed to register DPNS name …: already exists",
            ),
            (
                "vote_poll { document_type_name: domain, index_values: [string dash, string alice-bob] } not found",
                "vote_poll { document_type_name: domain, index_values: [string …, string …] } not found",
            ),
            (
                "index_values: [Text(\"dash\"), Text(\"alice\")]",
                "index_values: [Text(…), Text(…)]",
            ),
            (
                "Status { code: InvalidArgument, message: \"can't create document\", details: b\"\\x12 alice\", metadata: MetadataMap { headers: {\"dash-serialized-consensus-error-bin\": \"AAEC+yPWxZSJKWLeR32rx2DA+/9\"} }, source: None }",
                "Status { code: InvalidArgument, message: \"can't create document\", details: …, metadata: …",
            ),
            (
                "bytes yPWxZSJKWLeR32rx2DA+Qz/4k= in /data/data/org.dash.wallet.mobile/files",
                "bytes … in /data/data/org.dash.wallet.mobile/files",
            ),
            (
                "bytes b\"\\\"alice\\\" bob\" in {\"message\":\"name is taken\",\"label\":\"alice\"}",
                "bytes … in {…:\"name is taken\",…:…}",
            ),
            (
                "JsonSchemaError: \\\"Alice Smith\\\" is longer than 25 characters, 'Bob Lee' does not match",
                "JsonSchemaError: \\… is longer than 25 characters, … does not match",
            ),
            (
                "id 8fixtureXdentityYdBase58xxxx+yPW/9k= end, code: 482913",
                "id … end, code: …",
            ),
            ("opened \"dash:yAddr\"?label=secret\" b", "opened \"<link>"),
            (
                "'🦊Fox' does not match, ratio 1:0.42429871",
                "… does not match, ratio 1:…",
            ),
            (
                "pk=yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV&dn=Alice and more",
                "<link>",
            ),
            (
                "proof height 2580770, code: 40212, peer 203.0.113.7:9999, left 2580770",
                "proof height 258…, code: 40212, peer 203.0.113.7:9999, left …",
            ),
        ] {
            assert_eq!(mask(text, Numbers::JUDGED), masked);
        }
        assert_eq!(mask_value("\"busy\"", Numbers::JUDGED), "\"busy\"");
        if let Ok(home) = std::env::var("HOME") {
            assert_eq!(
                mask_value(&format!("{home}/x.log"), Numbers::JUDGED),
                "~/x.log"
            );
        }
    }

    #[test]
    fn a_message_hides_ids_amounts_names_and_bytes() {
        for id in [
            TXID,
            ADDRESS,
            NO_DIGIT,
            PLATFORM,
            PAYER,
            "6035710012345678901234567",
        ] {
            assert_eq!(
                mask(&format!("sent to ({id}):0"), Numbers::STAY),
                format!("sent to ({}):0", tag(id))
            );
        }
        assert_eq!(
            mask(&format!("identity={PAYER} left"), Numbers::JUDGED),
            format!("identity={} left", tag(PAYER))
        );
        for (text, masked) in [
            (
                "have 1.5 DASH, need 250000 duffs",
                "have … DASH, need … duffs",
            ),
            (
                "available: 12345, required: 1,234,567",
                "available: …, required: …",
            ),
            (
                "not enough balance for token: required 500, actual 3, action: Transfer",
                "not enough balance for token: required …, actual …, action: Transfer",
            ),
            (
                "required 2, min offer Some(5), max offer None; mint 7, max supply 90",
                "required …, min offer Some(…), max offer None; mint …, max supply …",
            ),
            (
                "requires at least 12; Balance=8, price 40, unbalance 3",
                "requires at least …; Balance=…, price …, unbalance 3",
            ),
            (
                "available 203.0.113.7:9999, 3 peers available, required2",
                "available 203.0.113.7:9999, 3 peers available, required2",
            ),
            (
                "not enough funds: 12 needed, 0 available",
                "not enough funds: … needed, … available",
            ),
            (
                "code 503 in 5s, Dash Core 22.1.0",
                "code 503 in 5s, Dash Core 22.1.0",
            ),
            (
                "al-ice.dash is taken; seed.dash.org",
                "….dash is taken; seed.dash.org",
            ),
            ("seed [18, 52, 86, 120, 154, 188, 222, 240]", "seed […]"),
            ("peers [1, 2, 3]", "peers [1, 2, 3]"),
            ("“é 日” — 日本", "“é 日” — 日本"),
            ("", ""),
        ] {
            assert_eq!(mask(text, Numbers::JUDGED), masked);
        }
        assert_eq!(
            mask("height 2580770 of 1.5 DASH", Numbers::STAY),
            "height 258… of … DASH"
        );
        assert_eq!(mask("card 6035710012345678", Numbers::STAY), "card …");
        assert_ne!(tag(PAYER), tag(PAYEE));
    }
}
