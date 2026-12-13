//! `TypeBox`'s IDNA hostname checks (`format/idna`): the `hostname` and
//! `idn-hostname` formats, with its own Punycode codec and Bidi rule.

use unicode_normalization::UnicodeNormalization;

use super::regexp::{static_regexp, JsRegExp};
use crate::utils::js::utf16_len;

static_regexp!(RE_RULE_HYPHEN_PLACEMENT, r"^(?!-).*(?<!-)$", "");
static_regexp!(RE_RULE_NOT_RESERVED_ACE, r"^(?!..--)", "");
static_regexp!(RE_ASCII_LDH, r"^[a-zA-Z0-9-]*$", "");
static_regexp!(RE_ARABIC_INDIC_DIGIT, r"[\u{0660}-\u{0669}]", "u");
static_regexp!(RE_MARK_NONSPACING, r"\p{Mn}", "u");
static_regexp!(RE_COMBINING_MARK, r"[\p{Mn}\p{Mc}\p{Me}]", "u");
static_regexp!(RE_LETTER, r"\p{L}", "u");
static_regexp!(RE_SCRIPT_GREEK, r"\p{Script=Greek}", "u");
static_regexp!(RE_SCRIPT_HEBREW, r"\p{Script=Hebrew}", "u");
static_regexp!(
    RE_SCRIPT_JAPANESE,
    r"[\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Han}]",
    "u"
);
static_regexp!(
    RE_SCRIPT_ARABIC_LETTER,
    r"[\p{Script=Arabic}\p{Script=Syriac}\p{Script=Thaana}\p{Script=Mandaic}]",
    "u"
);
static_regexp!(
    RE_VIRAMA,
    r"[\u{094d}\u{09cd}\u{0a4d}\u{0acd}\u{0b4d}\u{0bcd}\u{0c4d}\u{0ccd}\u{0d3b}\u{0d3c}\u{0d4d}\u{0dca}\u{1b44}\u{1baa}\u{1bab}\u{a9c0}\u{11046}\u{1107f}\u{110b9}\u{11133}\u{11134}\u{111c0}\u{11235}\u{1134d}\u{11442}\u{114c2}\u{115bf}\u{1163f}\u{116b6}\u{11c3f}\u{11d44}\u{11d45}]",
    "u"
);
static_regexp!(
    RE_RFC5892_DISALLOWED,
    r"[\u{0640}\u{07fa}\u{302e}\u{302f}\u{3031}\u{3032}\u{3033}\u{3034}\u{3035}\u{303b}]",
    "u"
);
static_regexp!(RE_EUROPEAN_NUMBER, r"[0-9]|[\u{06f0}-\u{06f9}]", "u");
static_regexp!(
    RE_PERMITTED_CATEGORY,
    r"\p{L}|[\u{002d}\u{002b}]|[\u{002e}\u{002c}\u{003a}\u{002f}]|\p{Nd}|\p{Mn}|\p{Mc}|[\u{00b7}\u{0375}\u{05f3}\u{05f4}\u{200c}\u{200d}\u{30fb}]|[\u{00df}\u{03c2}\u{06fd}\u{06fe}\u{0f0b}\u{3007}]",
    "u"
);

/// `Idna.IsHostname`: RFC 1123 hostnames, allowing valid Punycode labels.
pub(crate) fn is_hostname(value: &str) -> bool {
    utf16_len(value) <= 253
        && value.split('.').all(|label| {
            is_valid_label_length(label)
                && (is_ascii_label(label) || ace_body(label).and_then(puny_label).is_some())
        })
}

/// `Idna.IsIdnHostname`: internationalized hostnames after the UTS #46-style
/// mappings `TypeBox` applies.
pub(crate) fn is_idn_hostname(value: &str) -> bool {
    if value.contains(' ') {
        return false;
    }
    let normalized = normalize_hostname(value);
    if utf16_len(&normalized) > 253 {
        return false;
    }
    let mut domain = Label::Letter;
    for label in normalized.split('.') {
        if !is_valid_label_length(label) {
            return false;
        }
        let direction = match ace_body(label) {
            Some(body) => puny_label(body),
            None => unicode_label(label),
        };
        domain = match (domain, direction) {
            (_, None)
            | (Label::RightToLeft, Some(Label::Nonletter))
            | (Label::Nonletter, Some(Label::RightToLeft)) => return false,
            (previous, Some(Label::Letter)) => previous,
            (_, Some(label)) => label,
        };
    }
    true
}

fn is_valid_label_length(label: &str) -> bool {
    (1..=63).contains(&utf16_len(label))
}

fn normalize_hostname(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .nfc()
        .filter(|c| {
            !matches!(
                c,
                '\u{00AD}' | '\u{034F}' | '\u{180B}'..='\u{180D}' | '\u{200B}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'
            )
        })
        .map(|c| if matches!(c, '\u{002E}' | '\u{3002}' | '\u{FF0E}' | '\u{FF61}') { '.' } else { c })
        .collect()
}

fn is_ascii_label(value: &str) -> bool {
    RE_RULE_HYPHEN_PLACEMENT.test(value)
        && RE_RULE_NOT_RESERVED_ACE.test(value)
        && RE_ASCII_LDH.test(value)
}

/// `value.toLowerCase().startsWith('xn--')`. Only `X`/`x` and `N`/`n` lower
/// to `x`/`n`, so a match implies the first four bytes are ASCII.
fn ace_body(value: &str) -> Option<&str> {
    let (prefix, body) = value.split_at_checked(4)?;
    prefix.eq_ignore_ascii_case("xn--").then_some(body)
}

enum Label {
    Letter,
    RightToLeft,
    Nonletter,
}

fn puny_label(body: &str) -> Option<Label> {
    if body.rfind('-') == Some(0) {
        return None;
    }
    let decoded = decode(&body.to_lowercase()).filter(|decoded| !decoded.is_ascii())?;
    // A decoded RTL label triggers the domain rule, but the original
    // A-label always starts with the letter `x` when that rule checks it.
    Some(match unicode_label(&decoded)? {
        Label::RightToLeft => Label::RightToLeft,
        Label::Letter | Label::Nonletter => Label::Letter,
    })
}

fn unicode_label(value: &str) -> Option<Label> {
    if (!value.is_ascii() && encode(value).len() + 4 > 63)
        || (value.contains('\u{30FB}') && !RE_SCRIPT_JAPANESE.test(value))
        || value.starts_with('-')
        || value.ends_with('-')
        || value.chars().skip(2).take(2).eq(['-', '-'])
        || value.starts_with(|first| test_char(&RE_COMBINING_MARK, first))
    {
        return None;
    }
    let mut chars = value.chars().peekable();
    let mut previous = None;
    while let Some(current) = chars.next() {
        if test_char(&RE_RFC5892_DISALLOWED, current) || !test_char(&RE_PERMITTED_CATEGORY, current)
        {
            return None;
        }
        // `!prev` / `!next`: absent or U+0000.
        let next = chars.peek().copied().filter(|c| *c != '\0');
        let allowed = match current {
            // MIDDLE DOT (Catalan)
            '\u{00B7}' => previous == Some('l') && next == Some('l'),
            // Greek KERAIA
            '\u{0375}' => next.is_some_and(|c| test_char(&RE_SCRIPT_GREEK, c)),
            // Hebrew GERESH / GERSHAYIM
            '\u{05F3}' | '\u{05F4}' => previous.is_some_and(|c| test_char(&RE_SCRIPT_HEBREW, c)),
            // ZWNJ: RFC 5892 Appendix A.1
            '\u{200C}' => previous.is_some_and(|c| !c.is_ascii() || test_char(&RE_VIRAMA, c)),
            // ZWJ: RFC 5892 Appendix A.2
            '\u{200D}' => previous.is_some_and(|c| test_char(&RE_VIRAMA, c)),
            _ => true,
        };
        if !allowed {
            return None;
        }
        previous = Some(current);
    }
    // A right-to-left code point requires an RTL initial, no left-to-right
    // letters, and only one numeral system. Other labels need a letter
    // initial only if some label in the domain is RTL.
    let mut classes = value.chars().map(bidi_class);
    let label = match classes.next()? {
        Bidi::ArabicNumber => return None,
        Bidi::Right => Label::RightToLeft,
        Bidi::Left => Label::Letter,
        Bidi::EuropeanNumber | Bidi::Neutral => Label::Nonletter,
    };
    let rtl = matches!(label, Label::RightToLeft);
    let mut number = None;
    let valid = classes.all(|class| match class {
        Bidi::Left => !rtl,
        Bidi::Right => rtl,
        Bidi::ArabicNumber if !rtl => false,
        Bidi::ArabicNumber | Bidi::EuropeanNumber => *number.get_or_insert(class) == class,
        Bidi::Neutral => true,
    });
    valid.then_some(label)
}

/// Only Bidi distinctions used by the label rules. Nonspacing marks and
/// other neutral characters are allowed in either direction.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bidi {
    Left,
    Right,
    EuropeanNumber,
    ArabicNumber,
    Neutral,
}

fn bidi_class(c: char) -> Bidi {
    if test_char(&RE_EUROPEAN_NUMBER, c) {
        Bidi::EuropeanNumber
    } else if test_char(&RE_ARABIC_INDIC_DIGIT, c) {
        Bidi::ArabicNumber
    } else if test_char(&RE_MARK_NONSPACING, c) {
        Bidi::Neutral
    } else if test_char(&RE_SCRIPT_HEBREW, c) || test_char(&RE_SCRIPT_ARABIC_LETTER, c) {
        Bidi::Right
    } else if test_char(&RE_LETTER, c) {
        Bidi::Left
    } else {
        Bidi::Neutral
    }
}

fn test_char(regexp: &JsRegExp, c: char) -> bool {
    let mut buffer = [0_u8; 4];
    regexp.test(c.encode_utf8(&mut buffer))
}

// Labels have at most 63 UTF-16 units. A valid delta is bounded by the
// Unicode range times the label length, so JS arithmetic (including the
// signed shift in adapt) is exact. Reject overflow in malformed encodings.
const PUNYCODE_BASE: usize = 36;
const PUNYCODE_TMIN: usize = 1;
const PUNYCODE_TMAX: usize = 26;
const PUNYCODE_SKEW: usize = 38;
const PUNYCODE_DAMP: usize = 700;
const PUNYCODE_INITIAL_BIAS: usize = 72;
const PUNYCODE_INITIAL_N: usize = 128;
const PUNYCODE_DIGITS: &[u8; PUNYCODE_BASE] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// The Punycode threshold for digit position `position`.
fn threshold(position: usize, bias: usize) -> usize {
    position
        .saturating_sub(bias)
        .clamp(PUNYCODE_TMIN, PUNYCODE_TMAX)
}

fn adapt(delta: usize, num_points: usize, first_time: bool) -> usize {
    let divisor = if first_time { PUNYCODE_DAMP } else { 2 };
    let mut delta = delta / divisor;
    delta += delta / num_points;
    let mut scaled = 0;
    while delta > (PUNYCODE_BASE - PUNYCODE_TMIN) * PUNYCODE_TMAX / 2 {
        delta /= PUNYCODE_BASE - PUNYCODE_TMIN;
        scaled += PUNYCODE_BASE;
    }
    scaled + (PUNYCODE_BASE - PUNYCODE_TMIN + 1) * delta / (delta + PUNYCODE_SKEW)
}

/// `TypeBox`'s Punycode `Decode`. A decode error or a lone surrogate
/// (which no later label check permits) makes the label invalid.
fn decode(value: &str) -> Option<String> {
    let (basic, encoded) = value.rsplit_once('-').unwrap_or(("", value));
    if !basic.is_ascii() {
        return None;
    }
    let mut output: Vec<char> = basic.chars().collect();
    let mut input = encoded.bytes();
    let mut code = PUNYCODE_INITIAL_N;
    let mut insertion = 0_usize;
    let mut bias = PUNYCODE_INITIAL_BIAS;
    while input.len() > 0 {
        let old_insertion = insertion;
        let mut weight = 1_usize;
        let mut position = PUNYCODE_BASE;
        loop {
            let byte = input.next()?;
            let digit = usize::from(match byte {
                b'a'..=b'z' => byte - b'a',
                b'0'..=b'9' => byte - b'0' + 26,
                _ => return None,
            });
            insertion = insertion.checked_add(digit.checked_mul(weight)?)?;
            let limit = threshold(position, bias);
            if digit < limit {
                break;
            }
            weight = weight.checked_mul(PUNYCODE_BASE - limit)?;
            position += PUNYCODE_BASE;
        }
        let length = output.len() + 1;
        code = code.checked_add(insertion / length)?;
        let character = char::from_u32(u32::try_from(code).ok()?)?;
        bias = adapt(insertion - old_insertion, length, old_insertion == 0);
        insertion %= length;
        output.insert(insertion, character);
        insertion += 1;
    }
    Some(output.into_iter().collect())
}

/// `TypeBox`'s Punycode `Encode` (used only for the A-label length limit).
fn encode(input: &str) -> String {
    let mut result: String = input.chars().filter(char::is_ascii).collect();
    let basic_length = result.len();
    if basic_length > 0 {
        result.push('-');
    }
    let code_points = input.chars().map(|c| c as usize);
    let mut code = PUNYCODE_INITIAL_N;
    let mut delta = 0;
    let mut bias = PUNYCODE_INITIAL_BIAS;
    let mut handled = basic_length;
    while let Some(next_code) = code_points.clone().filter(|&point| point >= code).min() {
        delta += (next_code - code) * (handled + 1);
        code = next_code;
        for point in code_points.clone() {
            if point < code {
                delta += 1;
            }
            if point == code {
                let mut remainder = delta;
                let mut position = PUNYCODE_BASE;
                loop {
                    let limit = threshold(position, bias);
                    if remainder < limit {
                        break;
                    }
                    let digit = limit + (remainder - limit) % (PUNYCODE_BASE - limit);
                    result.push(char::from(PUNYCODE_DIGITS[digit]));
                    remainder = (remainder - limit) / (PUNYCODE_BASE - limit);
                    position += PUNYCODE_BASE;
                }
                result.push(char::from(PUNYCODE_DIGITS[remainder]));
                bias = adapt(delta, handled + 1, handled == basic_length);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        code += 1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punycode_round_trips() {
        assert_eq!(encode("münchen"), "mnchen-3ya");
        assert_eq!(decode("mnchen-3ya").as_deref(), Some("münchen"));
        assert_eq!(decode("mnchen-3y!"), None);
    }

    #[test]
    fn hostnames_follow_typebox() {
        assert!(is_hostname("example.com"));
        assert!(is_hostname("xn--mnchen-3ya.de"));
        assert!(!is_hostname("example.com."));
        assert!(!is_hostname("-bad.com"));
        assert!(!is_hostname("ab--c.com"));
        assert!(is_idn_hostname("münchen.de"));
        assert!(is_idn_hostname("例え.テスト"));
        assert!(!is_idn_hostname("a b"));
        assert!(!is_idn_hostname("l·a"));
        assert!(is_idn_hostname("l·l"));
    }
}
