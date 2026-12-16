//! `TypeBox` `Errors` (`schema/engine/*` `Error*` functions, `schema/errors.mjs`)
//! with the `en_US` locale messages (`system/locale/en_US.mjs`).
//!
//! Every keyword is evaluated (`TypeBox` combines them with `&`, not `&&`), so
//! all failures are reported in keyword order, up to `maxErrors` (8) per
//! context; `allOf`/`anyOf`/`oneOf`/`$ref` operands collect into their own
//! contexts first.

use super::context::{CheckContext, ErrorContext, Reports, SchemaError};
use super::engine::{
    const_matches, hash, instance_entries, is_max_length, is_min_length, properties_pattern,
    ref_target, type_mismatch, Engine, RefTarget, TypeMismatch,
};
use super::format;
use super::js_value::{usize_to_f64, JsError, JsObject, JsValue, TRUE_SCHEMA};
use super::keywords::{self, Items};
use super::resolve::Resolved;
use super::stack::RefScope;
use crate::utils::js::JsNumber;

type ErrorResult = Result<bool, JsError>;

/// One limit keyword in a [`NUMBER_LIMITS`]/[`COUNT_LIMITS`] row: name, the
/// keyword reader, the message's comparison or verb, and whether the value
/// passes the limit.
type LimitRow = (
    &'static str,
    fn(&JsValue) -> Option<f64>,
    &'static str,
    fn(f64, f64) -> bool,
);

/// The number keywords (`exclusiveMaximum`, `exclusiveMinimum`, `maximum`,
/// `minimum`) in the engine's order. `check` and `Errors` evaluate exactly
/// these four, in this order.
pub(crate) const NUMBER_LIMITS: [LimitRow; 4] = [
    (
        "exclusiveMaximum",
        keywords::exclusive_maximum,
        "<",
        |value, limit| value < limit,
    ),
    (
        "exclusiveMinimum",
        keywords::exclusive_minimum,
        ">",
        |value, limit| value > limit,
    ),
    ("maximum", keywords::maximum, "<=", |value, limit| {
        value <= limit
    }),
    ("minimum", keywords::minimum, ">=", |value, limit| {
        value >= limit
    }),
];

/// The count keywords in the engine's order: name, limit keyword, message
/// verb, and whether `count <verb> limit` passes.
const COUNT_LIMITS: [LimitRow; 4] = [
    (
        "minProperties",
        keywords::min_properties,
        "fewer than",
        |count, limit| count >= limit,
    ),
    (
        "maxProperties",
        keywords::max_properties,
        "more than",
        |count, limit| count <= limit,
    ),
    (
        "minItems",
        keywords::min_items,
        "fewer than",
        |count, limit| count >= limit,
    ),
    (
        "maxItems",
        keywords::max_items,
        "more than",
        |count, limit| count <= limit,
    ),
];

/// The instance path of a sub-value: `path` plus one JSON Pointer segment.
fn child_path(path: &str, segment: impl std::fmt::Display) -> String {
    format!("{path}/{segment}")
}

fn error(keyword: &'static str, instance_path: &str, message: String) -> SchemaError {
    SchemaError {
        keyword,
        instance_path: instance_path.to_owned(),
        required_properties: Vec::new(),
        message,
    }
}

impl Reports {
    /// A full report buffer suppresses formatting, never the check or its result.
    fn require(
        &mut self,
        passed: bool,
        keyword: &'static str,
        path: &str,
        message: impl std::fmt::Display,
    ) -> bool {
        if !passed {
            self.record(|| error(keyword, path, message.to_string()));
        }
        passed
    }
}

/// The message for `dependencies` and `dependentRequired`: `keys` must be
/// present when `key` is.
fn required_when_present(key: &str, keys: &[JsValue]) -> String {
    format!(
        "must have properties {} when property {key} is present",
        crate::utils::text::join_with(", ", keywords::strings(keys))
    )
}

impl<'s> Engine<'_, 's> {
    /// `ErrorSchema(stack, context, schemaPath, instancePath, schema, value)`.
    pub(crate) fn error_schema(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        value: &JsValue,
    ) -> ErrorResult {
        if cx.reports.at_capacity() {
            return Ok(false);
        }
        self.enter()?;
        self.stack.push(schema);
        let result = self.error_keywords(cx, path, schema, value);
        self.stack.pop(schema);
        self.leave();
        result
    }

    fn error_keywords(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        value: &JsValue,
    ) -> ErrorResult {
        if let JsValue::Bool(flag) = schema {
            return Ok(cx
                .reports
                .require(*flag, "boolean", path, "schema is false"));
        }
        let mut ok = true;
        if let Some(mismatch) = type_mismatch(schema, value) {
            cx.reports.record(|| {
                let message = match mismatch {
                    TypeMismatch::Name(name) => format!("must be {name}"),
                    TypeMismatch::Alternatives(names) => format!(
                        "must be either {}",
                        crate::utils::text::join_with(" or ", keywords::strings(names))
                    ),
                };
                error("type", path, message)
            });
            ok = false;
        }
        match value {
            JsValue::Object(object) => {
                ok &= self.error_object(cx, path, schema, value, object)?;
            }
            JsValue::Array(items) => {
                ok &= self.error_array(cx, path, schema, items)?;
            }
            JsValue::String(text) => {
                ok &= self.error_string(cx, path, schema, text)?;
            }
            JsValue::Number(number) => {
                ok &= !number.is_finite() || error_number(cx, path, schema, *number);
            }
            JsValue::Null | JsValue::Bool(_) | JsValue::Function(_) => {}
        }
        for reference in keywords::references(schema) {
            let (scope, target) = self.stack.resolve(reference)?;
            ok &= match scope {
                RefScope::Fresh => self.error_ref(cx, path, target, value)?,
                RefScope::Scoped => self.error_scoped_ref(cx, path, target, value)?,
            };
        }
        ok &= keywords::const_(schema).is_none_or(|constant| {
            cx.reports.require(
                const_matches(value, constant),
                "const",
                path,
                "must be equal to constant",
            )
        });
        ok &= keywords::enum_(schema).is_none_or(|options| {
            cx.reports.require(
                options.iter().any(|option| const_matches(value, option)),
                "enum",
                path,
                "must be equal to one of the allowed values",
            )
        });
        ok &= keywords::if_(schema).map_or(Ok(true), |condition| {
            self.error_if(cx, path, schema, condition, value)
        })?;
        if let Some(negated) = keywords::not(schema) {
            let passed = self.check_not(&mut cx.check, negated, value)?;
            ok &= cx.reports.require(passed, "not", path, "must not be valid");
        }
        for (combination, schemas) in keywords::combinations(schema) {
            let (passed, failed) = self.error_each(path, schemas, value)?;
            if combination.accepts(passed.len(), schemas.len()) {
                cx.check.merge(passed);
                continue;
            }
            ok = false;
            // A oneOf with several successes reports only the summary.
            if combination == keywords::Combination::All || passed.is_empty() {
                cx.reports.merge(failed);
            }
            if let Some((keyword, message)) = combination.summary() {
                cx.reports
                    .record(|| error(keyword, path, message.to_owned()));
            }
        }
        if let (Some(unevaluated), JsValue::Array(items)) =
            (keywords::unevaluated_items(schema), value)
        {
            ok &= self.error_unevaluated_items(cx, path, unevaluated, items)?;
        }
        ok &= keywords::unevaluated_properties(schema)
            .filter(|_| value.is_object())
            .map_or(Ok(true), |unevaluated| {
                self.error_unevaluated_properties(cx, path, unevaluated, value)
            })?;
        Ok(ok)
    }

    /// Each operand runs independently. Retain only successful check frames and
    /// the first reportable failures in operand order.
    fn error_each(
        &mut self,
        path: &str,
        schemas: &'s [JsValue],
        value: &JsValue,
    ) -> Result<(Vec<CheckContext>, Reports), JsError> {
        let mut passed = Vec::new();
        let mut failed = Reports::default();
        for schema in schemas {
            let mut next = ErrorContext::new();
            if self.error_schema(&mut next, path, schema, value)? {
                passed.push(next.check);
            } else {
                failed.merge(next.reports);
            }
        }
        Ok((passed, failed))
    }

    fn error_if(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        condition: &'s JsValue,
        value: &JsValue,
    ) -> ErrorResult {
        let then_schema = keywords::then(schema).unwrap_or(&TRUE_SCHEMA);
        let else_schema = keywords::else_(schema).unwrap_or(&TRUE_SCHEMA);
        let mut true_context = ErrorContext::new();
        let (context, branch, message) =
            if self.error_schema(&mut true_context, path, condition, value)? {
                (&mut true_context, then_schema, "must match \"then\" schema")
            } else {
                (&mut *cx, else_schema, "must match \"else\" schema")
            };
        let passed = self.error_schema(context, path, branch, value)?;
        let is_if = cx.reports.require(passed, "if", path, message);
        if is_if {
            cx.check.merge([true_context.check]);
        }
        Ok(is_if)
    }

    /// `ErrorRef`: errors surface from a fresh context; the schema path restarts at `#`.
    fn error_ref(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        target: Option<Resolved<'s>>,
        value: &JsValue,
    ) -> ErrorResult {
        let mut next = ErrorContext::new();
        if !self.error_scoped_ref(&mut next, path, target, value)? {
            cx.reports.merge(next.reports);
            return Ok(false);
        }
        cx.check.merge([next.check]);
        Ok(true)
    }

    /// `ErrorRecursiveRef` / `ErrorDynamicRef`: the target reports into this context.
    fn error_scoped_ref(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        target: Option<Resolved<'s>>,
        value: &JsValue,
    ) -> ErrorResult {
        match ref_target(target) {
            RefTarget::Schema(target) => self.error_schema(cx, path, target, value),
            RefTarget::Keywordless | RefTarget::Primitive(_) => Ok(false),
        }
    }

    /// One `properties`/`patternProperties` property: the child schema runs at
    /// `path/<key>` and its key is recorded.
    fn error_property(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        key: &str,
        property_schema: &'s JsValue,
        property_value: &JsValue,
    ) -> ErrorResult {
        cx.check.push();
        let result = self.error_schema(cx, &child_path(path, key), property_schema, property_value);
        cx.check.finish_child(result, |parent| parent.add_key(key))
    }

    /// One positional item: the item schema runs at `path/<index>` and its
    /// index is recorded.
    fn error_item(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        index: usize,
        item_schema: &'s JsValue,
        item: &JsValue,
    ) -> ErrorResult {
        cx.check.push();
        let result = self.error_schema(cx, &child_path(path, index), item_schema, item);
        cx.check
            .finish_child(result, |parent| parent.add_index(index))
    }

    /// Positional item schemas against the items at their indices.
    fn error_items(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schemas: &'s [JsValue],
        items: &[JsValue],
    ) -> ErrorResult {
        let mut ok = true;
        for (index, (item_schema, item)) in schemas.iter().zip(items).enumerate() {
            ok &= self.error_item(cx, path, index, item_schema, item)?;
        }
        Ok(ok)
    }

    /// `dependencies` stops at the first missing key per group;
    /// `dependentRequired` reports each missing key up to the context limit.
    fn error_dependencies(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        value: &JsValue,
        object: &JsObject,
    ) -> ErrorResult {
        let mut dependencies_ok = true;
        for (key, dependency) in
            keywords::active_dependencies(keywords::dependencies(schema), object)
        {
            dependencies_ok &= match dependency {
                JsValue::Array(keys) => {
                    let present = keywords::strings(keys).all(|name| object.has_property_key(name));
                    if !present {
                        cx.reports.record(|| {
                            error("dependencies", path, required_when_present(&key, keys))
                        });
                    }
                    present
                }
                _ => self.error_schema(cx, path, dependency, value)?,
            };
        }
        for (key, dependency) in
            keywords::active_dependencies(keywords::dependent_required(schema), object)
        {
            if let JsValue::Array(keys) = dependency {
                let mut message = None;
                for _ in keywords::strings(keys).filter(|name| !object.has_property_key(name)) {
                    dependencies_ok = false;
                    if cx.reports.at_capacity() {
                        break;
                    }
                    let message = message.get_or_insert_with(|| required_when_present(&key, keys));
                    cx.reports
                        .record(|| error("dependentRequired", path, message.clone()));
                }
            }
        }
        for (_, dependency) in
            keywords::active_dependencies(keywords::dependent_schemas(schema), object)
        {
            dependencies_ok &= self.error_schema(cx, path, dependency, value)?;
        }
        // Inherited keys can emit errors even when the object has no own keys.
        Ok(object.len() == 0 || dependencies_ok)
    }

    fn error_object(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        value: &JsValue,
        object: &JsObject,
    ) -> ErrorResult {
        let mut ok = true;
        let missing: Vec<String> = keywords::required(schema)
            .into_iter()
            .flat_map(keywords::strings)
            .filter(|key| !object.has_property_key(key))
            .map(str::to_owned)
            .collect();
        if !missing.is_empty() {
            cx.reports.record(|| SchemaError {
                keyword: "required",
                instance_path: path.to_owned(),
                message: format!("must have required properties {}", missing.join(", ")),
                required_properties: missing,
            });
            ok = false;
        }
        if let Some(additional) = keywords::additional_properties(schema) {
            let regexp = self.regexps.unicode(&properties_pattern(schema))?;
            let mut additional_keys = false;
            for (key, property_value) in object.entries() {
                let is_additional_property = regexp.test(key)
                    || self.error_property(cx, path, key, additional, property_value)?;
                additional_keys |= !is_additional_property;
            }
            ok &= cx.reports.require(
                !additional_keys,
                "additionalProperties",
                path,
                "must not have additional properties",
            );
        }
        ok &= self.error_dependencies(cx, path, schema, value, object)?;
        if let Some(pattern_properties) = keywords::pattern_properties(schema) {
            for (pattern, property_schema) in pattern_properties.entries() {
                let regexp = self.regexps.unicode(&pattern)?;
                for (key, property_value) in object.entries().filter(|(key, _)| regexp.test(key)) {
                    ok &= self.error_property(cx, path, key, property_schema, property_value)?;
                }
            }
        }
        if let Some(properties) = keywords::properties(schema) {
            for (key, property_schema) in properties.entries() {
                if let Some(property_value) = object.property(&key) {
                    ok &= self.error_property(cx, path, &key, property_schema, &property_value)?;
                }
            }
        }
        if let Some(names) = keywords::property_names(schema) {
            let mut invalid: Vec<&str> = Vec::new();
            for key in object.keys() {
                let valid = self.error_schema(
                    cx,
                    &child_path(path, key),
                    names,
                    &JsValue::String(key.to_owned()),
                )?;
                invalid.extend((!valid).then_some(key));
            }
            if !invalid.is_empty() {
                cx.reports.record(|| {
                    error(
                        "propertyNames",
                        path,
                        format!("property names {} are invalid", invalid.join(", ")),
                    )
                });
                ok = false;
            }
        }
        ok &= error_count(cx, path, schema, object.len(), "properties");
        Ok(ok)
    }

    #[allow(clippy::too_many_lines)] // One branch per array keyword, in TypeBox's order.
    fn error_array(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        items: &[JsValue],
    ) -> ErrorResult {
        let contains_message = "must contain at least 1 valid item";
        let contains = keywords::contains(schema);
        let min_contains = keywords::min_contains(schema);
        let max_contains = keywords::max_contains(schema);
        let item_schemas = keywords::items(schema);
        let prefix_items = keywords::prefix_items(schema);
        let mut ok = true;
        if let (Some(additional), Some(Items::Sized(tuple))) =
            (keywords::additional_items(schema), item_schemas)
        {
            // `G.Every`: stops at the first failing additional item.
            for (index, item) in items.iter().enumerate().skip(tuple.len()) {
                if !self.error_item(cx, path, index, additional, item)? {
                    ok = false;
                    break;
                }
            }
        }
        if let Some(contains) = contains.filter(|_| min_contains != Some(0.0)) {
            let matched =
                self.count_contains(&mut cx.check, contains, items, /*add_index*/ true)?;
            ok &= cx
                .reports
                .require(matched > 0.0, "contains", path, contains_message);
        }
        if let Some(item_schemas) = item_schemas {
            match item_schemas {
                Items::Sized(tuple) => {
                    ok &= self.error_items(cx, path, tuple, items)?;
                }
                Items::Unsized(item_schema) => {
                    let offset = prefix_items.map_or(0, <[JsValue]>::len);
                    for (index, item) in items.iter().enumerate().skip(offset) {
                        ok &= self.error_item(cx, path, index, item_schema, item)?;
                    }
                }
            }
        }
        if let (Some(limit), Some(contains)) = (max_contains, contains) {
            let passed =
                self.count_contains(&mut cx.check, contains, items, /*add_index*/ false)? <= limit;
            ok &= cx
                .reports
                .require(passed, "contains", path, contains_message);
        }
        ok &= error_count(cx, path, schema, items.len(), "items");
        if let (Some(limit), Some(contains)) = (min_contains, contains) {
            let passed =
                self.count_contains(&mut cx.check, contains, items, /*add_index*/ true)? >= limit;
            ok &= cx
                .reports
                .require(passed, "contains", path, contains_message);
        }
        if let Some(prefix) = prefix_items {
            ok &= self.error_items(cx, path, prefix, items)?;
        }
        if keywords::unique_items(schema) == Some(true) {
            let mut seen = std::collections::HashSet::new();
            let unique = items.iter().all(|item| seen.insert(hash(item)));
            ok &= cx
                .reports
                .require(unique, "uniqueItems", path, "must not have duplicate items");
        }
        Ok(ok)
    }

    fn error_string(
        &self,
        cx: &mut ErrorContext,
        path: &str,
        schema: &'s JsValue,
        text: &str,
    ) -> ErrorResult {
        let mut ok = true;
        ok &= keywords::max_length(schema).is_none_or(|limit| {
            cx.reports.require(
                is_max_length(text, limit),
                "maxLength",
                path,
                format_args!("must not have more than {} characters", JsNumber(limit)),
            )
        });
        ok &= keywords::min_length(schema).is_none_or(|limit| {
            cx.reports.require(
                is_min_length(text, limit),
                "minLength",
                path,
                format_args!("must not have fewer than {} characters", JsNumber(limit)),
            )
        });
        ok &= keywords::format(schema).is_none_or(|name| {
            cx.reports.require(
                format::test(name, text),
                "format",
                path,
                format_args!("must match format \"{name}\""),
            )
        });
        if let Some(pattern) = keywords::pattern(schema) {
            let passed = self.regexps.unicode(pattern)?.test(text);
            ok &= cx.reports.require(
                passed,
                "pattern",
                path,
                format_args!("must match pattern \"{pattern}\""),
            );
        }
        Ok(ok)
    }

    fn error_unevaluated_items(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        unevaluated: &'s JsValue,
        items: &[JsValue],
    ) -> ErrorResult {
        let depth = cx.check.depth();
        let mut all_evaluated = true;
        for (index, item) in items.iter().enumerate() {
            if cx.check.evaluated_at(depth).indices.contains(&index)
                || self.error_schema(&mut ErrorContext::new(), path, unevaluated, item)?
            {
                cx.check.add_index(index);
            } else {
                all_evaluated = false;
            }
        }
        Ok(cx.reports.require(
            all_evaluated,
            "unevaluatedItems",
            path,
            "must not have unevaluated items",
        ))
    }

    fn error_unevaluated_properties(
        &mut self,
        cx: &mut ErrorContext,
        path: &str,
        unevaluated: &'s JsValue,
        value: &JsValue,
    ) -> ErrorResult {
        let depth = cx.check.depth();
        let mut all_evaluated = true;
        for (key, property_value) in instance_entries(value) {
            if cx.check.evaluated_at(depth).keys.contains(key.as_ref()) {
                continue;
            }
            if self.error_schema(&mut ErrorContext::new(), path, unevaluated, property_value)? {
                cx.check.add_key(&key);
            } else {
                all_evaluated = false;
            }
        }
        Ok(cx.reports.require(
            all_evaluated,
            "unevaluatedProperties",
            path,
            "must not have unevaluated properties",
        ))
    }
}

fn error_number(cx: &mut ErrorContext, path: &str, schema: &JsValue, number: f64) -> bool {
    let mut ok = true;
    for (keyword, limit_of, comparison, passes) in NUMBER_LIMITS {
        ok &= limit_of(schema).is_none_or(|limit| {
            cx.reports.require(
                passes(number, limit),
                keyword,
                path,
                format_args!("must be {comparison} {}", JsNumber(limit)),
            )
        });
    }
    ok &= keywords::multiple_of(schema).is_none_or(|divisor| {
        cx.reports.require(
            super::engine::is_multiple_of(number, divisor),
            "multipleOf",
            path,
            format_args!("must be multiple of {}", JsNumber(divisor)),
        )
    });
    ok
}

/// The count keywords against `count`, in the engine's order: `unit` names the
/// counted thing in the message (`properties`, `items`).
fn error_count(
    cx: &mut ErrorContext,
    path: &str,
    schema: &JsValue,
    count: usize,
    unit: &str,
) -> bool {
    let mut ok = true;
    for (keyword, limit_of, verb, passes) in COUNT_LIMITS {
        ok &= limit_of(schema).is_none_or(|limit| {
            cx.reports.require(
                passes(usize_to_f64(count), limit),
                keyword,
                path,
                format_args!("must not have {verb} {} {unit}", JsNumber(limit)),
            )
        });
    }
    ok
}
