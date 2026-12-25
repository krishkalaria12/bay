//! What the phones may send to a search engine or a site for suggestions. An engine sees every keystroke this lets
//! through, so an address, an email address or anything that could be a password or a key stays on the phone. A word
//! held back by mistake only costs its web suggestions; the search itself still works.

use super::Pattern;
use super::engines::should_fetch_suggestions;
use super::pattern;
use super::url::fixup_url;

/// Addresses the shared check lets through while they are typed, or written with a full-width dot.
static PARTIAL_ADDRESS: Pattern = Pattern::new(|| {
    pattern(
        r"(?ix) ^(?:[0-9]{1,3}\.){2,}[0-9]{0,3}$ | (?:^|\s)www\.? (?:$|\S*$) | [a-z0-9-][。．｡][a-z0-9] | [@＠]\S",
    )
});

/// A secret named as one.
static NAMED_SECRET: Pattern = Pattern::new(|| {
    pattern(
        r"(?i)\b(?:password|passwd|passcode|pwd|pin|otp|token|secret|api[_-]?key)\s*[=:]\s*\S|\bbearer\s+\S{8}",
    )
});

/// Keys by how their makers start them, UUIDs and licence keys.
static KNOWN_KEY: Pattern = Pattern::new(|| {
    pattern(
        r"(?x) \b(?:
            [spr]k[-_](?:[a-z]{3,4}[-_])?[A-Za-z0-9]{16} | gh[pousr]_\w{6} | github_pat_ | glpat- | npm_[A-Za-z0-9]{12} | xox[a-z]- |
            (?:AKIA|ASIA)[A-Z0-9]{8} | AIza[\w-]{8} | eyJ[\w-]{8} |
            [0-9a-fA-F]{8}-[0-9a-fA-F]{4}(?:-|\b)
        )",
    )
});
static LICENCE_KEY: Pattern = Pattern::new(|| pattern(r"^(?:[A-Z0-9]{4,6}-){2,}[A-Z0-9]{1,8}$"));

/// Card and account numbers, in groups or not.
static LONG_NUMBER: Pattern = Pattern::new(|| pattern(r"\p{Nd}{12}|(?:\p{Nd}[ -]?){13}"));

/// Letters and digits that alternate in ordinary words: sizes ("10x20x30cm"), lengths of time ("1h30m45s"),
/// episodes ("s01e02e03") and formulas ("C8H10N4O2").
static MEASURE_OR_FORMULA: Pattern = Pattern::new(|| {
    pattern(
        r"(?x) ^(?i:
            [0-9]+(?:x[0-9]+)+[a-z]{0,8} |
            (?:[0-9]+(?:y|w|d|h|m|s|ms|min))+ |
            s[0-9]+(?:e[0-9]+)+
        )$ |
        ^[0-9]?(?:(?:Cl|Na|Br|Ca|Mg|Fe|Cu|Zn|Al|Si|Ag|Mn|Li|Ba|Pb|[HBCNOFPSKI])[0-9]{0,2})+$",
    )
});

/// Money and notes start a word with a sign that means nothing here: "$500", "US$1,000", "#1", "F#m7".
static ORDINARY_START: Pattern = Pattern::new(|| pattern(r"^(?:[#$]|[A-Z]{1,3}\$[0-9]|[A-Ga-g]#)"));

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Lower,
    Upper,
    Digit,
}

fn class(c: char) -> Option<Class> {
    if c.is_lowercase() {
        Some(Class::Lower)
    } else if c.is_uppercase() {
        Some(Class::Upper)
    } else {
        c.is_numeric().then_some(Class::Digit)
    }
}

/// How many pieces a run of letters and digits falls into: words with or without a capital, capitals, numbers.
/// "iPhone15Pro" is four.
fn pieces(run: &str) -> usize {
    let mut count = 0;
    let mut before = None;
    let mut capitals = 0;
    for now in run.chars().filter_map(class) {
        // One capital starts the word after it.
        let starts_word = now == Class::Lower && before == Some(Class::Upper) && capitals == 1;
        if before != Some(now) && !starts_word {
            count += 1;
        }
        capitals = if now == Class::Upper { capitals + 1 } else { 0 };
        before = Some(now);
    }
    count
}

/// Both letters and digits.
fn mixed(run: &str) -> bool {
    run.chars().any(char::is_numeric) && run.chars().any(char::is_alphabetic)
}

/// Letters and digits that change kind so often that no one would read them as words.
fn scrambled(run: &str) -> bool {
    let length = run.chars().count();
    let digits = run.chars().any(char::is_numeric);
    // The longest average piece, in tenths, that still reads as scrambled. A long run needs less to be
    // sure; a short one is asked too, or a password would leave a key at a time.
    let limit = match length {
        16.. if digits => 25,
        12.. => 20,
        10.. if digits => 20,
        8.. if digits => 19,
        5.. if digits => 11,
        _ => return false,
    };
    length * 10 <= pieces(run) * limit && !MEASURE_OR_FORMULA.is_match(run)
}

/// Signs people put in passwords. The ones that also join words, or do sums, count only beside a capital, a small
/// letter and a digit.
fn has_password_sign(word: &str, every_class: bool) -> bool {
    let mut before = ' ';
    word.chars().any(|c| {
        // "100%cotton", "5~10people".
        let ordinary = matches!(c, '%' | '~') && before.is_numeric();
        before = c;
        !ordinary
            && (matches!(
                c,
                '!' | '#' | '$' | '%' | '~' | '|' | '{' | '}' | '[' | ']' | '`'
            ) || every_class && matches!(c, '^' | '*' | '=' | '<' | '>' | '?'))
    })
}

fn looks_like_password(word: &str) -> bool {
    let word = ORDINARY_START
        .find(word)
        .map_or(word, |start| &word[start.end()..]);
    let every_class =
        mixed(word) && word.chars().any(char::is_lowercase) && word.chars().any(char::is_uppercase);
    if word.chars().count() >= 8 && mixed(word) && has_password_sign(word, every_class) {
        return true;
    }
    LICENCE_KEY.is_match(word) && word.split('-').filter(|group| mixed(group)).count() >= 2
        || word.split(|c| class(c).is_none()).any(scrambled)
}

/// Letters without small and capital forms (Han, kana, Arabic, Hindi) end a word: they are often written beside
/// numbers and Latin names without a space.
fn ends_word(c: char) -> bool {
    c.is_whitespace() || (!c.is_ascii() && class(c).is_none())
}

/// The words to send, when nothing in them should stay on the phone.
pub(super) fn words_to_send(text: &str) -> Option<&str> {
    let words = should_fetch_suggestions(text)?;
    let kept = fixup_url(words).is_some()
        || PARTIAL_ADDRESS.is_match(words)
        || NAMED_SECRET.is_match(words)
        || KNOWN_KEY.is_match(words)
        || LONG_NUMBER.is_match(words)
        || words.split(ends_word).any(looks_like_password);
    (!kept).then_some(words)
}

/// Whether `text` may leave the phone while it is typed. `suggestions_request_url` and `scope_suggest_request` ask
/// this themselves; the apps need it only for a source of their own.
#[uniffi::export]
pub fn may_send_for_suggestions(text: &str) -> bool {
    words_to_send(text).is_some()
}

#[cfg(test)]
mod tests {
    use super::may_send_for_suggestions as may_send;

    #[test]
    fn addresses_stay_on_the_phone() {
        let sent: Vec<_> = [
            "https://example.com/reset?token=1",
            "http://",
            "example.com",
            "example.co",
            "www.exam",
            "www.",
            "mail.example.org/inbox",
            "пример.рф",
            "例え.jp",
            "example。com",
            "localhost",
            "localhost:3000/admin",
            "app.localhost",
            "router.local",
            "nas:5000",
            "192.168.1.1",
            "192.168.1",
            "192.168.",
            "10.0.0.1:8080",
            "[fe80::1]",
            "2001:db8::1",
            "/etc/hosts",
            "~/notes",
            r"C:\Users\me",
            "docs/plan",
            "about:blank",
            "open example.com please",
        ]
        .into_iter()
        .filter(|text| may_send(text))
        .collect();
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    fn email_addresses_stay_on_the_phone() {
        let sent: Vec<_> = [
            "me@example.com",
            "first.last@",
            "first.last@exam",
            "mail me@example.com",
            "名前@example.jp",
            "me＠example.com",
        ]
        .into_iter()
        .filter(|text| may_send(text))
        .collect();
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    fn passwords_keys_and_long_numbers_stay_on_the_phone() {
        let sent: Vec<_> = [
            "Summer2024!",
            "Pa$$w0rd",
            "qwerty123!",
            "Tr0ub4dor&3",
            "kX9mQ2pL",
            "kX9mQ",
            "kX9$mQ2p",
            "Пароль2024!",
            "a1b2c3d4e5",
            "q7x2m9kd",
            "xKqPzRtLmWvN",
            "my wifi is kX9mQ2pL",
            "パスワードはkX9mQ2pL",
            "password = hunter",
            "Bearer abcdefghij",
            "9f86d081884c7d659a2feaa0c55ad015",
            "dGhpc2lzYXRva2Vu",
            "eyJhbGciOiJIUzI1NiJ9",
            "sk-proj-abcdefghijklmnop",
            "ghp_abcdef",
            "AKIAIOSFODNN7EXAMPLE",
            "550e8400-e29b-41d4-a716-446655440000",
            "AB12C-D34EF-5GH67",
            "4111 1111 1111 1111",
            "4111111111111111",
            "DE89 3704 0044 0532 0130 00",
        ]
        .into_iter()
        .filter(|text| may_send(text))
        .collect();
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    fn ordinary_searches_still_get_suggestions() {
        let held: Vec<_> = [
            "weather",
            "red pandas",
            "how to boil an egg?",
            "what does this mean",
            "iPhone15Pro",
            "iPhone15ProMax256GB",
            "RTX4090Ti",
            "RTX 5070 Ti vs 4080",
            "WH-1000XM5",
            "wh1000xm5",
            "Windows11Pro",
            "Euro2024",
            "COVID-19",
            "blink-182",
            "deadmau5",
            "3Blue1Brown",
            "C++",
            "c++20",
            "C# dictionary",
            "F#m7add9",
            "AT&T5G",
            "P!nk",
            "Yahoo!",
            "#hashtag2024",
            "$500 laptop",
            "US$1,000",
            "100% cotton",
            "100%cotton",
            "x^2+5x+6=0",
            "sin^2(x)+cos^2(x)=1",
            "C8H10N4O2",
            "B2B2C",
            "R2D2",
            "3x3x3 cube",
            "CH3CH2OH",
            "10x20x30cm",
            "1h30m45s",
            "s01e02e03",
            "1080p60fps",
            "utf8_general_ci",
            "linux_x86_64",
            "best-laptops-for-students-2024",
            "JavaScriptObjectNotation",
            "sk-learn",
            "npm_config_registry",
            "COVID-2019-NCOV",
            "2023 2024 2025 calendar",
            "python 3.12.1",
            "90210",
            "1984",
            "555 0199",
            "SW1A 1AA",
            "pin",
            "token ring",
            "pneumonoultramicroscopicsilicovolcanoconiosis",
            "Donaudampfschifffahrtsgesellschaftskapitän",
            "¿Qué tiempo hará mañana?",
            "où acheter du pain",
            "são paulo 2024",
            "погода в Москве",
            "Самсунг S24",
            "αθήνα καιρός",
            "東京の天気",
            "2024年12月25日の天気",
            "iPhone15ケース",
            "明日のNBA結果2025!",
            "아이폰15 케이스",
            "今日。明日",
            "दिल्ली का मौसम",
            "طقس القاهرة",
            "מזג אוויר",
            "ราคาทอง",
            "caf\u{e9} near me",
            "cafe\u{301} near me",
            "🍕 near me",
        ]
        .into_iter()
        .filter(|text| !may_send(text))
        .collect();
        assert!(held.is_empty(), "{held:?}");
    }
}
