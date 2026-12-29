//! Display sanitization for untrusted text from on-chain data contracts and
//! payment URIs.

use unicode_normalization::char::is_combining_mark;

/// Maximum length in Unicode scalar values for untrusted on-chain names and
/// notes shown in approval sheets.
pub const MAX_UNTRUSTED_TEXT_CHARS: usize = 64;

/// C0 and C1 controls, DEL, and the Unicode bidirectional marks, embeddings,
/// overrides and isolates.
pub fn is_control_or_bidi(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

/// Control characters, Unicode bidi/format characters, and line/paragraph
/// separators that can reorder or disguise untrusted display text.
pub fn is_display_format_control(c: char) -> bool {
    is_control_or_bidi(c)
        || matches!(
            c,
            '\u{00AD}'
                | '\u{180E}'
                | '\u{200B}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{2060}'..='\u{2064}'
                | '\u{206A}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0001}'
                | '\u{E0020}'..='\u{E007F}'
        )
}

/// Rejects empty, overly long (> [`MAX_UNTRUSTED_TEXT_CHARS`]), control, or
/// bidi/format strings from untrusted on-chain text.
pub fn clean_untrusted_text(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_UNTRUSTED_TEXT_CHARS {
        return None;
    }
    if trimmed.chars().any(is_display_format_control) {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Strips control and Unicode bidi/format characters from untrusted display
/// text, trimming surrounding whitespace. Returns `None` when empty after
/// stripping. When `max_chars` is `Some(n)`, keeps at most `n` Unicode scalar
/// values.
pub fn strip_display_controls(raw: &str, max_chars: Option<usize>) -> Option<String> {
    let filtered: String = raw
        .chars()
        .filter(|&c| !is_display_format_control(c))
        .collect();
    let trimmed = filtered.trim();
    if trimmed.is_empty() {
        return None;
    }
    match max_chars {
        Some(limit) => {
            let truncated: String = trimmed.chars().take(limit).collect();
            let final_trimmed = truncated.trim_end();
            (!final_trimmed.is_empty()).then(|| final_trimmed.to_owned())
        }
        None => Some(trimmed.to_owned()),
    }
}

/// The joiners and the variation selectors: they change how a neighbour
/// draws.
fn is_shaping(c: char) -> bool {
    matches!(
        c,
        '\u{180B}'..='\u{180F}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

/// Double quotation marks: Unicode's own (`Quotation_Mark`) and those that
/// look like one (its confusables of `"`, and ornaments). Letters are left
/// out, and angle and corner marks (`«`, `「`): real names hold them.
fn is_double_quote(c: char) -> bool {
    matches!(
        c,
        '"' | '\u{02BA}'
            | '\u{02DD}'
            | '\u{02EE}'
            | '\u{02F5}'
            | '\u{02F6}'
            | '\u{05F4}'
            | '\u{1CD3}'
            | '\u{201C}'..='\u{201F}'
            | '\u{2033}'
            | '\u{2034}'
            | '\u{2036}'
            | '\u{2037}'
            | '\u{2057}'
            | '\u{275D}'
            | '\u{275E}'
            | '\u{2760}'
            | '\u{2E42}'
            | '\u{3003}'
            | '\u{301D}'..='\u{301F}'
            | '\u{FF02}'
            | '\u{1F676}'..='\u{1F678}'
    )
}

/// Single marks, two of which make a double one: Unicode's confusables of
/// `'`, and those beside them.
fn is_single_quote(c: char) -> bool {
    matches!(
        c,
        '\'' | '`'
            | '\u{00B4}'
            | '\u{02B9}'
            | '\u{02BB}'..='\u{02BF}'
            | '\u{02C8}'
            | '\u{02CA}'
            | '\u{02CB}'
            | '\u{02F4}'
            | '\u{0374}'
            | '\u{0384}'
            | '\u{055A}'
            | '\u{055B}'
            | '\u{055D}'
            | '\u{05F3}'
            | '\u{07F4}'
            | '\u{07F5}'
            | '\u{144A}'
            | '\u{16CC}'
            | '\u{1FBD}'
            | '\u{1FBF}'
            | '\u{1FEF}'
            | '\u{1FFD}'
            | '\u{1FFE}'
            | '\u{2018}'..='\u{201B}'
            | '\u{2032}'
            | '\u{2035}'
            | '\u{275B}'
            | '\u{275C}'
            | '\u{2CFF}'
            | '\u{A78B}'
            | '\u{A78C}'
            | '\u{FF07}'
            | '\u{FF40}'
            | '\u{16F51}'
            | '\u{16F52}'
    )
}

fn is_kana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FC}' | '\u{FF66}'..='\u{FF9D}')
}

/// Whether `text` holds a double quotation mark, two single ones side by
/// side, or a mark that belongs on a letter without one.
fn holds_double_quote(text: &str) -> bool {
    let mut before: Option<char> = None;
    for c in text.chars() {
        let bare = before.is_none_or(|b| b.is_whitespace() || b == '\u{25CC}');
        let voiced = matches!(c, '\u{3099}'..='\u{309C}' | '\u{FF9E}' | '\u{FF9F}');
        if is_double_quote(c)
            || (is_combining_mark(c) && bare)
            || (voiced && !before.is_some_and(is_kana))
        {
            return true;
        }
        before = Some(c);
    }
    let drawn = |c: &char| {
        !(c.is_whitespace()
            || (is_combining_mark(*c) && !is_single_quote(*c))
            || is_shaping(*c)
            || is_blank_filler(*c)
            || is_display_format_control(*c))
    };
    let next = text.chars().filter(drawn).skip(1);
    (text.chars().filter(drawn))
        .zip(next)
        .any(|(a, b)| is_single_quote(a) && is_single_quote(b))
}

/// A name an on-chain contract chose, to stand in quotation marks:
/// [`clean_untrusted_text`], and `None` too for one that holds a quotation
/// mark or a character that can't be seen.
pub fn quotable_name(raw: &str) -> Option<String> {
    clean_untrusted_text(raw).filter(|name| visible(name) == *name && !holds_double_quote(name))
}

/// The longest coin name a swap service's list may give, in characters.
const MAX_TICKER_CHARS: usize = 24;

/// Whether `raw` is a coin's name as a swap service lists it: a
/// [`quotable_name`] of one short word. The error is the rule it breaks.
pub fn check_ticker(raw: &str) -> Result<(), &'static str> {
    match raw {
        "" => Err("empty"),
        _ if raw.chars().count() > MAX_TICKER_CHARS => Err("too long"),
        _ if raw.contains(char::is_whitespace) => Err("more than one word"),
        _ if quotable_name(raw).is_none() => Err("a character a name can't hold"),
        _ => Ok(()),
    }
}

/// One line of what can be seen of `raw`, at most `max_chars` of it with a
/// sign for the cut. `None` when nothing is left.
pub fn visible_line(raw: &str, max_chars: usize) -> Option<String> {
    let line = (visible(raw).split_whitespace().collect::<Vec<_>>()).join(" ");
    let mut shown: String = line.chars().take(max_chars).collect();
    if shown.len() < line.len() {
        shown.truncate(shown.trim_end().len());
        shown.push('…');
    }
    (!shown.is_empty()).then_some(shown)
}

/// `raw` with a sign for what can't be seen: `↵` for a line break, `�` for a
/// run of anything else that draws nothing where it stands. A tab is a
/// space. Whether a `�` stands for something says the second value: `raw`
/// may hold one itself.
pub fn mark_unseen(raw: &str) -> (String, bool) {
    let mut unseen = false;
    let mut out = String::with_capacity(raw.len());
    for (c, seen) in sight(&raw.replace("\r\n", "\n")) {
        match c {
            '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}' => out.push('↵'),
            '\t' => out.push(' '),
            _ if seen && !is_display_format_control(c) => out.push(c),
            _ => {
                unseen = true;
                if !out.ends_with('\u{FFFD}') {
                    out.push('\u{FFFD}');
                }
            }
        }
    }
    (out, unseen)
}

/// JSON text with what can't be seen in it escaped, its line breaks kept.
pub fn escape_unseen(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for (c, seen) in sight(json) {
        if c == '\n' || (seen && !is_display_format_control(c)) {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out
}

/// Characters outside [`is_display_format_control`] that draw nothing.
fn is_blank_filler(c: char) -> bool {
    matches!(
        c,
        '\u{034F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{2065}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E00FF}'
            | '\u{E01F0}'..='\u{E0FFF}'
    )
}

/// A sign that joins the consonant before it to the next one: a joiner after
/// it picks the letter's form, at the end of a word too.
fn is_virama(c: char) -> bool {
    matches!(
        c,
        '\u{094D}'
            | '\u{09CD}'
            | '\u{0A4D}'
            | '\u{0ACD}'
            | '\u{0B4D}'
            | '\u{0BCD}'
            | '\u{0C4D}'
            | '\u{0CCD}'
            | '\u{0D4D}'
            | '\u{0DCA}'
    )
}

/// The letters that spell a flag's region after U+1F3F4.
fn is_flag_tag(c: char) -> bool {
    matches!(c, '\u{E0020}'..='\u{E007F}')
}

/// `raw`'s characters, each with whether it can be seen where it stands. Not
/// so the format controls, the characters that draw nothing, and a shaping
/// mark that no neighbour uses (Persian, the Indic scripts and emoji use
/// them; Latin, Greek and Cyrillic never do).
fn sight(raw: &str) -> impl Iterator<Item = (char, bool)> {
    let shaped = |c: char| !(c.is_whitespace() || (c < '\u{0590}' && c.is_alphabetic()));
    let joined = move |c: char| shaped(c) && !c.is_ascii();
    let drawn = |c: char| {
        c.is_whitespace() || is_flag_tag(c) || !(is_display_format_control(c) || is_blank_filler(c))
    };
    let mut rest = raw.chars().filter(move |&c| drawn(c)).peekable();
    let mut before: Option<char> = None;
    raw.chars().map(move |c| {
        if !drawn(c) {
            return (c, false);
        }
        rest.next();
        let used = match c {
            // The zero-width non-joiner and joiner.
            '\u{200C}' | '\u{200D}' => {
                before.is_some_and(is_virama)
                    || (before.is_some_and(|b| joined(b) && !matches!(b, '\u{200C}' | '\u{200D}'))
                        && rest.peek().is_some_and(|&next| joined(next)))
            }
            // The variation selectors.
            '\u{FE00}'..='\u{FE0F}' => before.is_some_and(|b| {
                let keycap = matches!(b, '#' | '*' | '0'..='9');
                keycap || (joined(b) && !is_shaping(b))
            }),
            '\u{E0100}'..='\u{E01EF}' => before.is_some_and(|b| b >= '\u{2E80}' && !is_shaping(b)),
            '\u{180B}'..='\u{180D}' | '\u{180F}' => {
                before.is_some_and(|b| joined(b) && !is_shaping(b))
            }
            _ if is_flag_tag(c) => before.is_some_and(|b| b == '\u{1F3F4}' || is_flag_tag(b)),
            _ => true,
        };
        if used {
            before = Some(c);
        }
        (c, used)
    })
}

/// `raw` without what cannot be seen.
fn visible(raw: &str) -> String {
    sight(raw)
        .filter_map(|(c, seen)| seen.then_some(c))
        .collect()
}

/// The display name another user chose, as it is shown: one line of what can
/// be seen, without an at sign that starts a word, which only a username
/// carries. `None` when nothing is left.
pub fn profile_name(raw: &str) -> Option<String> {
    let at = |c: char| matches!(c, '@' | '\u{FE6B}' | '\u{FF20}');
    let line = (visible(raw).split_whitespace().collect::<Vec<_>>()).join(" ");
    let mut out = String::with_capacity(line.len());
    let mut chars = (line.trim_start_matches(|c| at(c) || c == ' ').chars()).peekable();
    while let Some(c) = chars.next() {
        let starts_word = !out.chars().next_back().is_some_and(char::is_alphanumeric)
            && chars.peek().is_some_and(|n| *n != ' ');
        if !(at(c) && starts_word) {
            out.push(c);
        }
    }
    let name = out.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The public message another user wrote, as it is shown: what can be seen,
/// its line breaks kept. `None` when nothing is left.
pub fn profile_message(raw: &str) -> Option<String> {
    let text = visible(&raw.replace("\r\n", "\n"));
    let text: String = (text.chars())
        .map(|c| {
            if c != '\n' && c.is_whitespace() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_name_is_one_line_of_visible_text() {
        for (raw, shown) in [
            ("Bob Builder", Some("Bob Builder")),
            ("  Bob\n\tBuilder\u{00A0}\u{2003} ", Some("Bob Builder")),
            ("\u{202E}ecila\u{202C}", Some("ecila")),
            ("al\u{200B}i\u{2060}ce\u{FEFF}", Some("alice")),
            ("al\u{200D}i\u{200C}ce", Some("alice")),
            ("1\u{200D}2", Some("12")),
            ("al\u{FE0F}ice\u{E0101}", Some("alice")),
            ("\u{0430}\u{200D}\u{0431}", Some("\u{0430}\u{0431}")),
            ("ali\u{034F}ce\u{3164}", Some("alice")),
            ("ali\u{180B}c\u{1D173}e\u{E0002}\u{E0061}", Some("alice")),
            ("\u{3164}\u{2800}", None),
            ("\u{202E}\u{200D}", None),
            ("   ", None),
            ("", None),
        ] {
            assert_eq!(profile_name(raw).as_deref(), shown, "{raw:?}");
        }
        // Scripts and emoji that need the joiners and selectors keep them.
        for kept in [
            "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}",
            "\u{0D28}\u{0D4D}\u{200D}\u{0D2E}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{2764}\u{FE0F}\u{200D}\u{1F525}",
            "1\u{FE0F}\u{20E3}",
            "\u{0D2E}\u{0D4B}\u{0D39}\u{0D28}\u{0D4D}\u{200D}",
            "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            "\u{0634}\u{0627}\u{062F}\u{06CC}",
        ] {
            assert_eq!(profile_name(kept).as_deref(), Some(kept));
        }
    }

    #[test]
    fn a_profile_name_never_starts_a_word_with_an_at_sign() {
        for (raw, shown) in [
            ("@alice", Some("alice")),
            ("@@ alice", Some("alice")),
            ("\u{FF20}alice", Some("alice")),
            ("\u{FE6B}alice", Some("alice")),
            ("\u{200B}@alice", Some("alice")),
            ("Alice @alice", Some("Alice alice")),
            ("Alice (@alice)", Some("Alice (alice)")),
            ("Alice .@@alice", Some("Alice .alice")),
            ("Bob @ Dash", Some("Bob @ Dash")),
            ("bob@dash.org", Some("bob@dash.org")),
            ("@", None),
        ] {
            assert_eq!(profile_name(raw).as_deref(), shown, "{raw:?}");
        }
    }

    #[test]
    fn a_profile_message_keeps_its_lines() {
        assert_eq!(
            profile_message(" Hi\r\n\u{2067}@bob\u{2028}here\u{200B} ").as_deref(),
            Some("Hi\n@bob here")
        );
        assert_eq!(profile_message("\n\u{200B}\n"), None);
    }

    #[test]
    fn clean_untrusted_text_rejects_controls_bidi_format_and_overlong() {
        assert_eq!(
            clean_untrusted_text("  Dash Dollar  ").as_deref(),
            Some("Dash Dollar")
        );
        assert_eq!(clean_untrusted_text(""), None);
        assert_eq!(clean_untrusted_text("   "), None);
        assert_eq!(
            clean_untrusted_text(&"a".repeat(MAX_UNTRUSTED_TEXT_CHARS)).as_deref(),
            Some("a".repeat(MAX_UNTRUSTED_TEXT_CHARS).as_str())
        );
        assert_eq!(
            clean_untrusted_text(&"a".repeat(MAX_UNTRUSTED_TEXT_CHARS + 1)),
            None
        );
        for bad in [
            "a\u{0000}b",
            "a\nb",
            "a\u{007F}b",
            "a\u{0085}b",
            "a\u{061C}b",
            "a\u{200E}b",
            "a\u{200F}b",
            "a\u{202A}b",
            "a\u{202E}b",
            "a\u{2066}b",
            "a\u{2069}b",
            "a\u{200B}b",
            "a\u{2028}b",
            "a\u{2060}b",
            "a\u{FEFF}b",
            "a\u{00AD}b",
            "a\u{E0041}b",
        ] {
            assert_eq!(clean_untrusted_text(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn strip_display_controls_removes_controls_and_caps_length() {
        assert_eq!(
            strip_display_controls("  Pay\u{202E}0.01\n\u{2066}now\u{200B} ", None).as_deref(),
            Some("Pay0.01now")
        );
        assert_eq!(
            strip_display_controls("\u{202E}\u{0007}\u{2066}", None),
            None
        );
        assert_eq!(
            strip_display_controls(&"x".repeat(80), Some(MAX_UNTRUSTED_TEXT_CHARS)).as_deref(),
            Some("x".repeat(MAX_UNTRUSTED_TEXT_CHARS).as_str())
        );
        // Preserves legitimate ZWJ emoji.
        assert_eq!(
            strip_display_controls("Team \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", None)
                .as_deref(),
            Some("Team \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}")
        );
    }

    #[test]
    fn the_unseen_leaves_a_sign() {
        for (raw, shown) in [
            ("Pay\u{202E}0.01", "Pay\u{FFFD}0.01"),
            ("one\r\ntwo\nthree", "one↵two↵three"),
            (
                "a\u{200B}\n\u{200F}b\u{0007}\u{FEFF}",
                "a\u{FFFD}↵\u{FFFD}b\u{FFFD}",
            ),
            ("a\u{E0041}\u{E0042}\n", "a\u{FFFD}↵"),
            ("a\u{E0100}\u{3164}b", "a\u{FFFD}b"),
            ("tab\tstop", "tab stop"),
            ("Rent «May» 👍🏽 ❤️‍🔥", "Rent «May» 👍🏽 ❤️‍🔥"),
            ("🏴\u{E0067}\u{E0062}\u{E007F}", "🏴\u{FFFD}"),
            ("漢\u{E0100}\u{E0101}\u{E0102}", "漢\u{E0100}\u{FFFD}"),
            (
                "5\u{FE0F}\u{20E3} 5\u{E0105}",
                "5\u{FE0F}\u{20E3} 5\u{FFFD}",
            ),
            ("a\u{1BCA0}\u{1BCA1}", "a\u{FFFD}"),
            ("漢\u{200D}\u{200D}\u{200D}字", "漢\u{200D}\u{FFFD}字"),
            ("می\u{200C}خواهم", "می\u{200C}خواهم"),
        ] {
            assert_eq!(mark_unseen(raw).0, shown);
        }
        assert_eq!(
            escape_unseen("{\n  \"a\": \"b\u{202E}c\u{E0041}é\"\n}"),
            "{\n  \"a\": \"b\\u202ec\\udb40\\udc41é\"\n}"
        );
    }

    #[test]
    fn a_sign_of_its_own_stands_for_nothing_unseen() {
        for (raw, unseen) in [
            ("a\u{FFFD}b\nc", false),
            ("a\u{200B}b", true),
            ("\u{FFFD}\u{200B}", true),
        ] {
            assert_eq!(mark_unseen(raw).1, unseen, "{raw:?}");
        }
    }

    #[test]
    fn a_ticker_is_one_short_word() {
        for name in [
            "USDC",
            "USDC.e",
            "$WIF",
            "1INCH",
            "BTC-B",
            "stETH",
            "XAUt0",
            "BTC(OMNI)",
        ] {
            assert_eq!(check_ticker(name), Ok(()));
        }
        for (name, rule) in [
            ("", "empty"),
            ("a b", "more than one word"),
            ("a\"b", "a character a name can't hold"),
            ("a\u{200B}b", "a character a name can't hold"),
            (&"T".repeat(25), "too long"),
        ] {
            assert_eq!(check_ticker(name), Err(rule), "{name:?}");
        }
    }

    #[test]
    fn a_line_shows_what_can_be_seen_and_its_cut() {
        for (raw, shown) in [
            ("Café «Étoile»", Some("Café «Étoile»")),
            ("متجر العم", Some("متجر العم")),
            ("カフェ\u{202E}\n二号", Some("カフェ 二号")),
            ("a longer name", Some("a longer…")),
            ("\u{3164}\u{200B} ", None),
        ] {
            assert_eq!(
                visible_line(raw, 13 - usize::from(raw.starts_with("a l")) * 4).as_deref(),
                shown
            );
        }
    }

    /// Every `Quotation_Mark` of Unicode 18 (PropList.txt) and every
    /// confusable of `"` and `'` (confusables.txt), each decided.
    #[test]
    fn every_double_quotation_mark_is_known() {
        let name = |mark: &str| format!("Gold{mark}VIP");
        let refused = |mark: &str| quotable_name(&name(mark)).is_none();
        for mark in [
            '"', '“', '”', '„', '‟', '⹂', '〝', '〞', '〟', '＂', '″', '‶', '‴', '‷', '⁗', '״',
            '˝', 'ʺ', '˶', 'ˮ', '˵', '〃', '\u{1CD3}', '❝', '❞', '❠', '🙶', '🙷', '🙸',
        ] {
            assert!(refused(&mark.to_string()), "{:04X}", mark as u32);
        }
        for mark in [
            '\'', '‘', '’', '‚', '‛', '＇', '՝', '⳿', '׳', '′', '‵', '՚', '՛', '`', '｀', '´', '΄',
            '᾽', '᾿', '῾', 'ʹ', 'ˈ', 'ˊ', 'ˋ', '˴', 'ʻ', 'ʽ', 'ʼ', 'ʾ', 'ꞌ', 'Ꞌ', 'ߴ', 'ߵ', '❛',
            '❜', '\u{1FEF}', '\u{1FFD}', 'ᑊ', 'ᛌ', '𖽑', '𖽒',
        ] {
            assert!(!refused(&mark.to_string()), "{:04X}", mark as u32);
            for pair in [format!("{mark}{mark}"), format!("{mark} {mark}")] {
                assert!(refused(&pair), "{:04X}", mark as u32);
            }
        }
        assert!(refused("’'"));
        // Angle and corner marks.
        for mark in [
            '«', '»', '‹', '›', '「', '」', '『', '』', '﹁', '﹂', '﹃', '﹄', '｢', '｣',
        ] {
            assert!(!refused(&format!("{mark}{mark}")), "{:04X}", mark as u32);
        }
        // Marks without their letter, and what can't be seen.
        for text in [
            "\u{0301}Gold",
            "Gold \u{0301}",
            "\u{064B}Gold",
            "\u{0591}Gold",
            "Gold \u{093E}Coin",
            "\u{0E34}Gold",
            "Gold\u{309B}",
            "Gold\u{3099}",
            "Gold\u{FF9E}",
            "Gold\u{3164}",
            "Gold\u{200D}",
            "Gold\u{1BCA0}",
        ] {
            assert_eq!(quotable_name(text), None, "{text:?}");
        }
        for text in [
            "Dash Dollar",
            "L'Or",
            "D’Or d’Été",
            "«Or»",
            "「金」",
            "5′ run",
            "zo\u{030B}l",
            "コ゛ールト",
            "コ\u{3099}ールト",
            "ｺﾞｰﾙﾄﾞ",
            "می\u{200C}خواهم",
            "كِتَاب ذَهَب",
            "זָהָב",
            "हिन्दी सिक्का",
            "ทองคำ ที่ดี",
            "1️⃣ ❤️",
        ] {
            assert_eq!(quotable_name(text).as_deref(), Some(text));
        }
    }
}
