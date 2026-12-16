//! JavaScript built-in semantics the TS utilities rely on: `String.prototype.trim`,
//! UTF-16 `length`, `Number.prototype.toString`, `String(value)`, JS object
//! key enumeration order, and `JSON.stringify`.

use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::utils::text::join_with;

/// JS truthiness of a JSON value.
#[must_use]
pub(crate) fn js_truthy(value: &JsonValue) -> bool {
    match value {
        JsonValue::Null => false,
        JsonValue::Bool(flag) => *flag,
        JsonValue::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        JsonValue::String(text) => !text.is_empty(),
        JsonValue::Array(_) | JsonValue::Object(_) => true,
    }
}

/// Whether `c` is removed by JS `String.prototype.trim` (`WhiteSpace` and
/// `LineTerminator` code points). Differs from [`char::is_whitespace`]: JS trims
/// U+FEFF and keeps U+0085.
#[must_use]
pub(crate) const fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{000B}' | '\u{000C}' | '\r' | ' ' | '\u{00A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// JS `string.trim()`.
#[must_use]
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_whitespace)
}

/// Shared `Number(string)` grammar; callers retain their own radix rounding.
pub(crate) fn number_with_radix(text: &str, parse_radix: impl FnOnce(&str, u32) -> f64) -> f64 {
    let trimmed = js_trim(text);
    match trimmed.as_bytes() {
        b"" => 0.0,
        b"Infinity" | b"+Infinity" => f64::INFINITY,
        b"-Infinity" => f64::NEG_INFINITY,
        [b'0', b'x' | b'X', _, ..] => parse_radix(&trimmed[2..], 16),
        [b'0', b'o' | b'O', _, ..] => parse_radix(&trimmed[2..], 8),
        [b'0', b'b' | b'B', _, ..] => parse_radix(&trimmed[2..], 2),
        // Rust accepts case-insensitive inf, infinity and NaN in addition
        // to the signed decimal grammar. JS only accepts Infinity as above.
        _ if trimmed.contains(['i', 'I', 'n', 'N']) => f64::NAN,
        _ => trimmed.parse().unwrap_or(f64::NAN),
    }
}

/// JS `string.length`: UTF-16 code units.
#[must_use]
pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The longest prefix of `text` with at most `max_units` UTF-16 code units
/// that does not split a character (JS `text.slice(0, max_units)` without a
/// dangling surrogate).
#[must_use]
pub(crate) fn utf16_prefix(text: &str, max_units: usize) -> &str {
    let mut units = 0;
    for (index, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max_units {
            return &text[..index];
        }
    }
    text
}

/// JS `Number.parseFloat(text)`: the longest decimal-literal prefix after
/// leading whitespace (`"1000ms"` → 1000, `"Infinity"` → ∞), `NaN` when none.
#[must_use]
pub(crate) fn js_parse_float(text: &str) -> f64 {
    let text = text.trim_start_matches(is_js_whitespace);
    let bytes = text.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    if text[end..].starts_with("Infinity") {
        return if bytes.first() == Some(&b'-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let digits_start = end;
    end = scan_digits(bytes, end);
    let mut has_digits = end > digits_start;
    if bytes.get(end) == Some(&b'.') {
        let fraction_start = end + 1;
        let fraction_end = scan_digits(bytes, fraction_start);
        if has_digits || fraction_end > fraction_start {
            has_digits = true;
            end = fraction_end;
        }
    }
    if !has_digits {
        return f64::NAN;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let exponent_digits =
            end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent_end = scan_digits(bytes, exponent_digits);
        if exponent_end > exponent_digits {
            end = exponent_end;
        }
    }
    text[..end].parse().unwrap_or(f64::NAN)
}

/// The index just past the run of ASCII digits at `start`, which may be the
/// end of `bytes` (an empty run ends there).
fn scan_digits(bytes: &[u8], start: usize) -> usize {
    start
        + bytes[start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(bytes.len() - start)
}

/// Largest magnitude below which an integral double is printed as an integer.
const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

/// A JS number as JSON: integral values below 2^53 become integers (JS prints
/// `1`, not `1.0`); non-finite values become `null`, as `JSON.stringify` writes them.
#[must_use]
pub(crate) fn js_number_value(number: f64) -> JsonValue {
    if !number.is_finite() {
        return JsonValue::Null;
    }
    if number.fract() == 0.0 && number.abs() < MAX_EXACT_INTEGER {
        // The guard proves the conversion exact: whole value, |v| < 2^53.
        #[allow(clippy::cast_possible_truncation)]
        return JsonValue::from(number as i64);
    }
    serde_json::Number::from_f64(number).map_or(JsonValue::Null, JsonValue::Number)
}

/// ECMAScript `Number::toString(x)` (radix 10): the shortest round-trip
/// digits, in fixed notation for 1e-7 ≤ |x| < 1e21 and exponent notation
/// (`1e+21`, `1.5e-7`) otherwise.
#[must_use]
pub(crate) fn number_to_js_string(number: f64) -> String {
    if number.is_nan() {
        return "NaN".to_owned();
    }
    if number == 0.0 {
        return "0".to_owned();
    }
    if number.is_infinite() {
        return if number > 0.0 {
            "Infinity"
        } else {
            "-Infinity"
        }
        .to_owned();
    }
    if number < 0.0 {
        return format!("-{}", number_to_js_string(-number));
    }
    // `{:e}` prints the shortest round-trip digits: `d[.ddd]e<exp>`.
    let scientific = format!("{number:e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .unwrap_or((scientific.as_str(), "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let k = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let n = exponent + 1;
    // `n` counts the digits before the decimal point: fixed notation places a
    // point from the first digit through 21 digits, and covers small magnitudes.
    if (1..=21).contains(&n) {
        if k <= n {
            let zeros = usize::try_from(n - k).unwrap_or(0);
            return format!("{digits}{}", "0".repeat(zeros));
        }
        let split = usize::try_from(n).unwrap_or(0);
        return format!("{}.{}", &digits[..split], &digits[split..]);
    }
    if (-5..=0).contains(&n) {
        let zeros = usize::try_from(-n).unwrap_or(0);
        return format!("0.{}{digits}", "0".repeat(zeros));
    }
    let sign = if n - 1 < 0 { '-' } else { '+' };
    let magnitude = (n - 1).abs();
    if digits.len() == 1 {
        format!("{digits}e{sign}{magnitude}")
    } else {
        format!("{}.{}e{sign}{magnitude}", &digits[..1], &digits[1..])
    }
}

/// JS `String(value)` for a JSON value.
#[must_use]
pub(crate) fn js_to_string(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "null".to_owned(),
        JsonValue::Bool(flag) => flag.to_string(),
        JsonValue::Number(number) => number
            .as_i64()
            .map(|integer| integer.to_string())
            .or_else(|| number.as_u64().map(|integer| integer.to_string()))
            .unwrap_or_else(|| number_to_js_string(number.as_f64().unwrap_or(f64::NAN))),
        JsonValue::String(text) => text.clone(),
        JsonValue::Array(items) => join_with(
            ",",
            items.iter().map(|item| match item {
                JsonValue::Null => String::new(),
                other => js_to_string(other),
            }),
        ),
        JsonValue::Object(_) => "[object Object]".to_owned(),
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`): the calendar arithmetic behind every `Date.parse`
/// and HTTP-date reader in the crate.
#[must_use]
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The array index a JS property key denotes: a canonical decimal below
/// 2^32 - 1. JS objects enumerate such keys first, in ascending order.
#[must_use]
pub(crate) fn array_index_key(key: &str) -> Option<u32> {
    if key.is_empty()
        || (key.len() > 1 && key.starts_with('0'))
        || !key.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

/// `entries` in JS own-key order: array-index keys first (ascending), then
/// the rest in insertion order.
#[must_use]
pub(crate) fn js_order<K: AsRef<str>, V>(entries: impl IntoIterator<Item = (K, V)>) -> Vec<(K, V)> {
    let mut indexed: Vec<(u32, K, V)> = Vec::new();
    let mut named: Vec<(K, V)> = Vec::new();
    for (key, value) in entries {
        match array_index_key(key.as_ref()) {
            Some(index) => indexed.push((index, key, value)),
            None => named.push((key, value)),
        }
    }
    indexed.sort_by_key(|(index, _, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .chain(named)
        .collect()
}

/// Keys in JS own-key order.
#[must_use]
pub(crate) fn js_key_order<K: AsRef<str>>(keys: impl IntoIterator<Item = K>) -> Vec<K> {
    js_order(keys.into_iter().map(|key| (key, ())))
        .into_iter()
        .map(|(key, ())| key)
        .collect()
}

/// An object in JS own-key order; the object itself when it has no
/// array-index key, which is already that order.
#[must_use]
pub(crate) fn js_ordered_object(map: JsonObject) -> JsonObject {
    if !map.keys().any(|key| array_index_key(key).is_some()) {
        return map;
    }
    js_order(map).into_iter().collect()
}

/// An object's entries in JS enumeration order.
#[must_use]
pub(crate) fn js_object_entries(map: &JsonObject) -> Vec<(&String, &JsonValue)> {
    js_order(map)
}

/// JS `JSON.stringify(value)`.
#[must_use]
pub(crate) fn json_stringify(value: &JsonValue) -> String {
    let mut out = String::new();
    write_json(value, None, 0, &mut out);
    out
}

/// JS `JSON.stringify(value, null, 2)`.
#[must_use]
pub(crate) fn json_stringify_pretty(value: &JsonValue) -> String {
    let mut out = String::new();
    write_json(value, Some("  "), 0, &mut out);
    out
}

/// JS `JSON.stringify(value, null, indent)` with a string indent.
#[must_use]
pub(crate) fn json_stringify_indent(value: &JsonValue, indent: &str) -> String {
    let mut out = String::new();
    write_json(value, Some(indent), 0, &mut out);
    out
}

fn write_json(value: &JsonValue, indent: Option<&str>, depth: usize, out: &mut String) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        JsonValue::Number(number) => {
            if let Some(integer) = number.as_i64() {
                out.push_str(&integer.to_string());
            } else if let Some(integer) = number.as_u64() {
                out.push_str(&integer.to_string());
            } else {
                let float = number.as_f64().unwrap_or(f64::NAN);
                if float.is_finite() {
                    out.push_str(&number_to_js_string(float));
                } else {
                    out.push_str("null");
                }
            }
        }
        JsonValue::String(text) => out.push_str(&JsonValue::String(text.clone()).to_string()),
        JsonValue::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline_indent(indent, depth + 1, out);
                write_json(item, indent, depth + 1, out);
            }
            newline_indent(indent, depth, out);
            out.push(']');
        }
        JsonValue::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (index, (key, item)) in js_object_entries(map).into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                newline_indent(indent, depth + 1, out);
                out.push_str(&JsonValue::String(key.clone()).to_string());
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                write_json(item, indent, depth + 1, out);
            }
            newline_indent(indent, depth, out);
            out.push('}');
        }
    }
}

fn newline_indent(indent: Option<&str>, depth: usize, out: &mut String) {
    if let Some(indent) = indent {
        out.push('\n');
        for _ in 0..depth {
            out.push_str(indent);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn prints_numbers_like_ecmascript() {
        // Expected strings computed with node.
        let cases = [
            (0.000_003, "0.000003"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (123_456_789_012_345_680_000.0, "123456789012345680000"),
            (1e-7, "1e-7"),
            (0.1 + 0.2, "0.30000000000000004"),
            (-2.5e-10, "-2.5e-10"),
            (255.0, "255"),
            (1e300, "1e+300"),
        ];
        for (number, expected) in cases {
            assert_eq!(number_to_js_string(number), expected);
        }
    }

    #[test]
    fn parses_floats_like_number_parse_float() {
        let cases = [
            (" 12px", 12.0),
            ("1e3x", 1000.0),
            (".5", 0.5),
            ("-.5e-1", -0.05),
            ("Infinityx", f64::INFINITY),
            ("1e", 1.0),
            ("5.", 5.0),
        ];
        for (text, expected) in cases {
            assert!(
                (js_parse_float(text) - expected).abs() < 1e-12
                    || js_parse_float(text).is_infinite(),
                "{text}"
            );
        }
        assert!(js_parse_float("+-1").is_nan());
        assert!(js_parse_float("abc").is_nan());
    }

    #[test]
    fn stringifies_like_json_stringify() {
        let value = json!({ "b": 1, "2": 2, "10": 3, "01": 4, "a": [1.5, 1e21, null] });
        assert_eq!(
            json_stringify_pretty(&value),
            "{\n  \"2\": 2,\n  \"10\": 3,\n  \"b\": 1,\n  \"01\": 4,\n  \"a\": [\n    1.5,\n    1e+21,\n    null\n  ]\n}"
        );
        assert_eq!(
            json_stringify(&json!({ "x": [], "y": {} })),
            r#"{"x":[],"y":{}}"#
        );
        assert_eq!(js_trim("\u{FEFF} a \u{2028}"), "a");
        assert_eq!(utf16_len("a🙈"), 3);
        assert_eq!(utf16_prefix("a🙈b", 2), "a");
    }
}
