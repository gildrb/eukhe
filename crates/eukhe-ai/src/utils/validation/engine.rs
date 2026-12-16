//! Shared machinery of `TypeBox`'s schema engine (`schema/engine`): the
//! evaluation state, `$ref` target classification, and the value guards
//! (`Guard.IsDeepEqual`, grapheme lengths, `Hashing.Hash`, multipleOf).

use std::borrow::Cow;

use super::js_value::{
    compare_utf16, is_integer, js_min3, JsError, JsObject, JsValue, FALSE_SCHEMA,
};
use super::keywords::{self, Members};
use super::regexp::RegExpCache;
use super::resolve::Resolved;
use super::stack::Stack;

/// Which `TypeBox` evaluator a check follows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The JIT-compiled `Validator.Check` (Node's default).
    Compiled,
    /// The interpreted `Schema.Check` / `Schema.Errors` engine.
    Interpreted,
}

/// Nesting limit standing in for V8's call stack: schema recursion that never
/// consumes the value (`{"$ref": "#"}`) throws `RangeError` like the TS.
/// The validation thread's stack (`VALIDATION_STACK_BYTES`) is sized for it.
const MAX_DEPTH: usize = 512;

/// The state of one `Check` or `Errors` run.
pub(crate) struct Engine<'v, 's> {
    pub(crate) regexps: &'v RegExpCache,
    pub(crate) stack: Stack<'s>,
    pub(crate) mode: Mode,
    depth: usize,
}

impl<'v, 's> Engine<'v, 's> {
    pub(crate) fn new(root: &'s JsValue, regexps: &'v RegExpCache, mode: Mode) -> Self {
        Self {
            regexps,
            stack: Stack::new(root),
            mode,
            depth: 0,
        }
    }

    pub(crate) fn enter(&mut self) -> Result<(), JsError> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH)
            .then_some(())
            .ok_or_else(JsError::stack_overflow)
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
    }
}

/// A `$ref`-family target after `?? false`.
pub(crate) enum RefTarget<'s> {
    /// A schema object or boolean schema.
    Schema(&'s JsValue),
    /// An array or function: no keywords, so the compiled check passes while
    /// the interpreter rejects it (`Schema.IsSchema` fails).
    Keywordless,
    /// A primitive: compiling it throws `'type' in <value>`; the interpreter
    /// rejects it.
    Primitive(JsError),
}

pub(crate) fn ref_target(resolved: Option<Resolved<'_>>) -> RefTarget<'_> {
    match resolved {
        None => RefTarget::Schema(&FALSE_SCHEMA),
        Some(Resolved::Value(value @ (JsValue::Object(_) | JsValue::Bool(_)))) => {
            RefTarget::Schema(value)
        }
        Some(Resolved::Value(JsValue::Array(_) | JsValue::Function(_)) | Resolved::Function) => {
            RefTarget::Keywordless
        }
        Some(Resolved::Value(
            value @ (JsValue::Null | JsValue::Number(_) | JsValue::String(_)),
        )) => RefTarget::Primitive(in_operator_error(value)),
        Some(Resolved::Number(number)) => {
            RefTarget::Primitive(in_operator_error(&JsValue::Number(number)))
        }
    }
}

/// The `TypeError` of `'type' in value` on a primitive schema.
pub(crate) fn in_operator_error(value: &JsValue) -> JsError {
    JsError::type_error(format!(
        "Cannot use 'in' operator to search for 'type' in {}",
        value.primitive_to_string()
    ))
}

/// `Object.entries(value)` of an object or array instance.
pub(crate) fn instance_entries(value: &JsValue) -> impl Iterator<Item = (Cow<'_, str>, &JsValue)> {
    Members::of(value).into_iter().flat_map(Members::entries)
}

/// `GetPropertiesPattern(schema)`: the pattern matching every key covered by
/// `patternProperties` or `properties`.
pub(crate) fn properties_pattern(schema: &JsValue) -> String {
    let mut pattern = String::from("(");
    for key in keywords::pattern_properties(schema)
        .into_iter()
        .flat_map(Members::keys)
    {
        pattern.push_str(&key);
        pattern.push('|');
    }
    for key in keywords::properties(schema)
        .into_iter()
        .flat_map(Members::keys)
    {
        pattern.push('^');
        pattern.extend(escape_pattern(&key));
        pattern.push_str("$|");
    }
    if pattern.len() == 1 {
        return "(?!)".to_owned();
    }
    pattern.pop();
    pattern.push(')');
    pattern
}

/// `key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')`.
fn escape_pattern(key: &str) -> impl Iterator<Item = char> + '_ {
    key.chars()
        .flat_map(|c| {
            let escaped = matches!(
                c,
                '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
            );
            [escaped.then_some('\\'), Some(c)]
        })
        .flatten()
}

/// `CanAdditionalPropertiesFast`: the compiled check counts own keys instead.
pub(crate) fn can_additional_properties_fast(schema: &JsValue) -> Option<usize> {
    let required = keywords::required(schema)?;
    let properties = keywords::properties(schema)?;
    let fast = keywords::pattern_properties(schema).is_none()
        && matches!(
            keywords::additional_properties(schema),
            Some(JsValue::Bool(false))
        )
        && properties.key_count() == required.len();
    fast.then_some(required.len())
}

/// `Schema.IsType` value checks (`CheckTypeName`).
fn check_type_name(name: &str, value: &JsValue) -> bool {
    match name {
        "object" => matches!(value, JsValue::Object(_)),
        "array" => matches!(value, JsValue::Array(_)),
        "boolean" => matches!(value, JsValue::Bool(_)),
        "integer" => matches!(value, JsValue::Number(number) if is_integer(*number)),
        "number" => matches!(value, JsValue::Number(number) if number.is_finite()),
        "null" => matches!(value, JsValue::Null),
        "string" => matches!(value, JsValue::String(_)),
        // Native functions are constructors per `Guard.IsConstructor` (`[native code]`).
        "constructor" | "function" => matches!(value, JsValue::Function(_)),
        "bigint" | "symbol" | "undefined" | "void" => false,
        _ => true,
    }
}

pub(super) enum TypeMismatch<'s> {
    Name(&'s str),
    Alternatives(&'s [JsValue]),
}

/// One matching name admits the value. One non-string invalidates the
/// keyword, so only an array of mismatches (including an empty one) fails.
pub(super) fn type_mismatch<'s>(schema: &'s JsValue, value: &JsValue) -> Option<TypeMismatch<'s>> {
    match keywords::get(schema, "type")? {
        JsValue::String(name) => {
            (!check_type_name(name, value)).then_some(TypeMismatch::Name(name))
        }
        JsValue::Array(names) => names
            .iter()
            .all(|item| super::js_string(item).is_some_and(|name| !check_type_name(name, value)))
            .then_some(TypeMismatch::Alternatives(names)),
        JsValue::Null
        | JsValue::Bool(_)
        | JsValue::Number(_)
        | JsValue::Object(_)
        | JsValue::Function(_) => None,
    }
}

/// `Guard.IsValueLike(value) ? value === constant : Guard.IsDeepEqual(value, constant)`.
pub(crate) fn const_matches(value: &JsValue, constant: &JsValue) -> bool {
    deep_equal(value, constant)
}

/// `Guard.IsDeepEqual(left, right)`.
fn deep_equal(left: &JsValue, right: &JsValue) -> bool {
    match (left, right) {
        (JsValue::Array(left_items), JsValue::Array(right_items)) => {
            left_items.len() == right_items.len()
                && left_items
                    .iter()
                    .zip(right_items)
                    .all(|(left, right)| deep_equal(left, right))
        }
        (JsValue::Object(left_object), JsValue::Object(right_object)) => {
            deep_equal_object(left_object, right_object.len(), |key| right_object.get(key))
        }
        // `Object.getOwnPropertyNames(array)` lists the indices and `length`.
        (JsValue::Object(left_object), JsValue::Array(right_items)) => {
            deep_equal_object(left_object, right_items.len() + 1, |key| match key {
                "length" => Some(Cow::Owned(JsValue::Number(super::js_value::usize_to_f64(
                    right_items.len(),
                )))),
                _ => crate::utils::js::array_index_key(key)
                    .and_then(|index| usize::try_from(index).ok())
                    .and_then(|index| right_items.get(index))
                    .map(Cow::Borrowed),
            })
        }
        (JsValue::Array(_) | JsValue::Object(_), _) => false,
        (
            JsValue::Null
            | JsValue::Bool(_)
            | JsValue::Number(_)
            | JsValue::String(_)
            | JsValue::Function(_),
            _,
        ) => super::js_value::strict_equals(left, right),
    }
}

/// The object case of `Guard.IsDeepEqual`: the same key count, and for every
/// key of `left` a deep-equal value on the right (`right_value` derives the
/// right side's value for a key; `None`: the key is absent there).
fn deep_equal_object<'a>(
    left: &JsObject,
    right_count: usize,
    right_value: impl Fn(&str) -> Option<Cow<'a, JsValue>>,
) -> bool {
    left.len() == right_count
        && left
            .entries()
            .all(|(key, value)| right_value(key).is_some_and(|right| deep_equal(value, &right)))
}

/// `Guard.IsMultipleOf(dividend, divisor)` for a finite dividend.
pub(crate) fn is_multiple_of(dividend: f64, divisor: f64) -> bool {
    if is_integer(dividend) && (1.0 / divisor) % 1.0 == 0.0 {
        return true;
    }
    let remainder = dividend % divisor;
    js_min3(
        remainder.abs(),
        (remainder - divisor).abs(),
        (remainder + divisor).abs(),
    ) < 1e-10
}

// ------------------------------------------------------------------
// Grapheme lengths (guard/string.mjs)
// ------------------------------------------------------------------

fn is_modifier(point: char) -> bool {
    matches!(point, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{FE20}'..='\u{FE2F}' | '\u{FE00}'..='\u{FE0F}')
}

fn is_regional_indicator(point: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&point)
}

/// `TypeBox` groups modifiers, joined points, then one regional pair.
/// Rust strings contain whole scalars, so no UTF-16 surrogate walk is needed.
fn count_reaches(mut value: &str, reached: impl Fn(f64) -> bool) -> bool {
    if value.is_ascii() {
        return reached(super::js_value::usize_to_f64(value.len()));
    }
    let mut count = 0.0;
    while let Some(first) = value.chars().next() {
        count += 1.0;
        if reached(count) {
            return true;
        }
        value = value[first.len_utf8()..].trim_start_matches(is_modifier);
        // A trailing joiner has no following point and starts its own cluster.
        while let Some(rest) = value.strip_prefix('\u{200D}') {
            let Some(next) = rest.chars().next() else {
                break;
            };
            value = rest[next.len_utf8()..].trim_start_matches(is_modifier);
        }
        if is_regional_indicator(first) {
            value = value.strip_prefix(is_regional_indicator).unwrap_or(value);
        }
    }
    false
}

/// `Guard.IsMinLength(value, minLength)`: at least `minLength` graphemes.
pub(crate) fn is_min_length(value: &str, min_length: f64) -> bool {
    min_length <= 0.0 || count_reaches(value, |count| count >= min_length)
}

/// `Guard.IsMaxLength(value, maxLength)`: at most `maxLength` graphemes.
pub(crate) fn is_max_length(value: &str, max_length: f64) -> bool {
    !count_reaches(value, |count| count > max_length)
}

// ------------------------------------------------------------------
// Hashing.Hash (FNV-1a 64) for uniqueItems
// ------------------------------------------------------------------

struct Fnv(u64);

impl Fnv {
    fn byte(&mut self, byte: u8) {
        self.0 ^= u64::from(byte);
        self.0 = self.0.wrapping_mul(1_099_511_628_211);
    }

    fn string(&mut self, text: &str) {
        self.byte(10);
        text.bytes().for_each(|byte| self.byte(byte));
    }

    fn value(&mut self, value: &JsValue) {
        match value {
            JsValue::Number(number) => {
                self.byte(7);
                number
                    .to_le_bytes()
                    .into_iter()
                    .for_each(|byte| self.byte(byte));
            }
            JsValue::Array(items) => {
                self.byte(0);
                for item in items {
                    self.value(item);
                }
            }
            JsValue::Bool(flag) => {
                self.byte(2);
                self.byte(u8::from(*flag));
            }
            JsValue::Null => self.byte(6),
            JsValue::Object(object) => {
                self.byte(8);
                let mut entries: Vec<(&str, &JsValue)> = object
                    .entries()
                    .filter(|(key, _)| *key != "constructor")
                    .collect();
                entries.sort_by(|(left, _), (right, _)| compare_utf16(left, right));
                for (key, value) in entries {
                    self.string(key);
                    self.value(value);
                }
            }
            JsValue::String(text) => self.string(text),
            JsValue::Function(function) => {
                self.byte(4);
                self.string(&function.source());
            }
        }
    }
}

/// `Hashing.Hash(value)`.
pub(crate) fn hash(value: &JsValue) -> u64 {
    let mut fnv = Fnv(14_695_981_039_346_656_037);
    fnv.value(value);
    fnv.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grapheme_lengths_follow_typebox() {
        assert!(is_max_length("abc", 3.0));
        assert!(!is_max_length("abcd", 3.0));
        // "e" + combining acute counts as one grapheme.
        assert!(is_max_length("e\u{301}", 1.0));
        assert!(!is_min_length("e\u{301}", 2.0));
        // Astral characters count once.
        assert!(is_max_length("😀😀", 2.0));
        assert!(is_min_length("ab", -1.0));
        assert!(is_max_length("a\u{200d}b\u{301}", 1.0));
        assert!(is_min_length("a\u{200d}", 2.0));
        assert!(is_max_length("\u{1f1e6}\u{1f1e7}\u{1f1e8}", 2.0));
    }

    #[test]
    fn multiple_of_tolerates_float_error() {
        assert!(is_multiple_of(0.3, 0.1));
        assert!(is_multiple_of(10.0, 0.5));
        assert!(!is_multiple_of(10.0, 3.0));
        assert!(is_multiple_of(7.0, 0.0001));
    }

    #[test]
    fn hash_ignores_constructor_keys_and_key_order() {
        let left = JsValue::from_json(&serde_json::json!({ "a": 1, "b": [true, null] }));
        let right =
            JsValue::from_json(&serde_json::json!({ "b": [true, null], "a": 1, "constructor": 5 }));
        assert_eq!(hash(&left), hash(&right));
        assert_ne!(
            hash(&JsValue::Number(1.0)),
            hash(&JsValue::String("1".to_owned()))
        );
    }
}
