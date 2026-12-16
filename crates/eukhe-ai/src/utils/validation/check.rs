//! `TypeBox` `Check` (`schema/engine/*` `Check*` functions): a boolean
//! validation of a value against a schema.
//!
//! Node runs the JIT-compiled checker; it agrees with the interpreter except
//! where [`Mode::Compiled`] says otherwise: the `additionalProperties` own-key
//! count fast path, `not` discarding the inner context, and keywordless `$ref`
//! targets (arrays, functions) passing.

use super::context::CheckContext;
use super::engine::{
    can_additional_properties_fast, const_matches, hash, instance_entries, is_max_length,
    is_min_length, is_multiple_of, properties_pattern, ref_target, type_mismatch, Engine, Mode,
    RefTarget,
};
use super::format;
use super::js_value::{usize_to_f64, JsError, JsObject, JsValue, TRUE_SCHEMA};
use super::keywords::{self, Items};
use super::resolve::Resolved;
use super::stack::RefScope;

type CheckResult = Result<bool, JsError>;

/// Runs `check` on a keyword's value when the keyword is present; `true` when
/// the keyword is present and its check fails.
fn keyword_failed<T>(keyword: Option<T>, check: impl FnOnce(T) -> CheckResult) -> CheckResult {
    keyword.map_or(Ok(false), |keyword| check(keyword).map(|passed| !passed))
}

impl<'s> Engine<'_, 's> {
    /// `CheckSchema(stack, context, schema, value)`.
    pub(crate) fn check_schema(
        &mut self,
        cx: &mut CheckContext,
        schema: &'s JsValue,
        value: &JsValue,
    ) -> CheckResult {
        self.enter()?;
        self.stack.push(schema);
        let result = self.check_keywords(cx, schema, value);
        self.stack.pop(schema);
        self.leave();
        result
    }

    fn check_property(
        &mut self,
        cx: &mut CheckContext,
        key: &str,
        schema: &'s JsValue,
        value: &JsValue,
    ) -> CheckResult {
        cx.push();
        let result = self.check_schema(cx, schema, value);
        cx.finish_child(result, |parent| parent.add_key(key))
    }

    fn check_keywords(
        &mut self,
        cx: &mut CheckContext,
        schema: &'s JsValue,
        value: &JsValue,
    ) -> CheckResult {
        if let JsValue::Bool(flag) = schema {
            return Ok(*flag);
        }
        if type_mismatch(schema, value).is_some() {
            return Ok(false);
        }
        // The value's own keywords: one dispatch on its type. A non-finite
        // number carries none of the number keywords.
        let passed = match value {
            JsValue::Object(object) => self.check_object(cx, schema, value, object),
            JsValue::Array(items) => self.check_array(cx, schema, items),
            JsValue::String(text) => self.check_string(schema, text),
            JsValue::Number(number) => Ok(!number.is_finite() || check_number(schema, *number)),
            JsValue::Null | JsValue::Bool(_) | JsValue::Function(_) => Ok(true),
        }?;
        if !passed {
            return Ok(false);
        }
        for reference in keywords::references(schema) {
            let (scope, target) = self.stack.resolve(reference)?;
            if !self.check_ref_target(cx, scope, target, value)? {
                return Ok(false);
            }
        }
        if keywords::const_(schema).is_some_and(|constant| !const_matches(value, constant)) {
            return Ok(false);
        }
        if keywords::enum_(schema)
            .is_some_and(|options| !options.iter().any(|option| const_matches(value, option)))
        {
            return Ok(false);
        }
        if keyword_failed(keywords::if_(schema), |condition| {
            self.check_schema(cx, condition, value).and_then(|passed| {
                let branch = if passed {
                    keywords::then(schema).unwrap_or(&TRUE_SCHEMA)
                } else {
                    keywords::else_(schema).unwrap_or(&TRUE_SCHEMA)
                };
                self.check_schema(cx, branch, value)
            })
        })? {
            return Ok(false);
        }
        if keyword_failed(keywords::not(schema), |negated| {
            self.check_not(cx, negated, value)
        })? {
            return Ok(false);
        }
        for (combination, schemas) in keywords::combinations(schema) {
            let passed = self.check_each(schemas, value)?;
            if !combination.accepts(passed.len(), schemas.len()) {
                return Ok(false);
            }
            cx.merge(passed);
        }
        if let (Some(unevaluated), JsValue::Array(items)) =
            (keywords::unevaluated_items(schema), value)
        {
            if !self.check_unevaluated_items(cx, unevaluated, items)? {
                return Ok(false);
            }
        }
        Ok(!keyword_failed(
            keywords::unevaluated_properties(schema).filter(|_| value.is_object()),
            |unevaluated| self.check_unevaluated_properties(cx, unevaluated, value),
        )?)
    }

    /// Runs each schema in a fresh context; returns the passing contexts.
    pub(crate) fn check_each(
        &mut self,
        schemas: &'s [JsValue],
        value: &JsValue,
    ) -> Result<Vec<CheckContext>, JsError> {
        let mut passed = Vec::new();
        for schema in schemas {
            let mut next = CheckContext::new();
            if self.check_schema(&mut next, schema, value)? {
                passed.push(next);
            }
        }
        Ok(passed)
    }

    /// `CheckNot`; the compiled form never merges the inner context.
    pub(crate) fn check_not(
        &mut self,
        cx: &mut CheckContext,
        negated: &'s JsValue,
        value: &JsValue,
    ) -> CheckResult {
        let mut next = CheckContext::new();
        let is_not = !self.check_schema(&mut next, negated, value)?;
        if is_not && self.mode == Mode::Interpreted {
            cx.merge([next]);
        }
        Ok(is_not)
    }

    /// `CheckRef` / `CheckRecursiveRef` / `CheckDynamicRef`: what a resolved
    /// target yields. A schema target runs in a fresh context merged on success
    /// (`RefScope::Fresh`) or in the context at hand (`RefScope::Scoped`); the
    /// remaining targets carry no keywords, so the compiled check passes them
    /// while the interpreter rejects them.
    fn check_ref_target(
        &mut self,
        cx: &mut CheckContext,
        scope: RefScope,
        target: Option<Resolved<'s>>,
        value: &JsValue,
    ) -> CheckResult {
        match (ref_target(target), self.mode) {
            (RefTarget::Schema(target), Mode::Compiled | Mode::Interpreted) => match scope {
                RefScope::Fresh => {
                    let mut next = CheckContext::new();
                    let result = self.check_schema(&mut next, target, value)?;
                    if result {
                        cx.merge([next]);
                    }
                    Ok(result)
                }
                RefScope::Scoped => self.check_schema(cx, target, value),
            },
            (RefTarget::Keywordless, Mode::Compiled) => Ok(true),
            (RefTarget::Primitive(error), Mode::Compiled) => Err(error),
            (RefTarget::Keywordless | RefTarget::Primitive(_), Mode::Interpreted) => Ok(false),
        }
    }

    fn check_object(
        &mut self,
        cx: &mut CheckContext,
        schema: &'s JsValue,
        value: &JsValue,
        object: &JsObject,
    ) -> CheckResult {
        if keywords::required(schema).is_some_and(|required| {
            !keywords::strings(required).all(|key| object.has_property_key(key))
        }) {
            return Ok(false);
        }
        if keyword_failed(keywords::additional_properties(schema), |additional| {
            self.check_additional_properties(cx, schema, additional, object)
        })? {
            return Ok(false);
        }
        // All three dependency keywords share one rule; the first failure wins.
        for (_, dependency) in [
            keywords::dependencies(schema),
            keywords::dependent_required(schema),
            keywords::dependent_schemas(schema),
        ]
        .into_iter()
        .flat_map(|members| keywords::active_dependencies(members, object))
        {
            let holds = match dependency {
                JsValue::Array(keys) => {
                    keywords::strings(keys).all(|key| object.has_property_key(key))
                }
                _ => self.check_schema(cx, dependency, value)?,
            };
            if !holds {
                return Ok(false);
            }
        }
        if let Some(pattern_properties) = keywords::pattern_properties(schema) {
            for (pattern, property_schema) in pattern_properties.entries() {
                let regexp = self.regexps.unicode(&pattern)?;
                for (key, property_value) in object.entries().filter(|(key, _)| regexp.test(key)) {
                    if !self.check_property(cx, key, property_schema, property_value)? {
                        return Ok(false);
                    }
                }
            }
        }
        if let Some(properties) = keywords::properties(schema) {
            // `InexactOptionalCheck` (`value[key] === undefined`) only holds for
            // absent keys, which already pass, so it is omitted.
            for (key, property_schema) in properties.entries() {
                if let Some(property_value) = object.property(&key) {
                    if !self.check_property(cx, &key, property_schema, &property_value)? {
                        return Ok(false);
                    }
                }
            }
        }
        if let Some(names) = keywords::property_names(schema) {
            for key in object.keys() {
                if !self.check_schema(cx, names, &JsValue::String(key.to_owned()))? {
                    return Ok(false);
                }
            }
        }
        if keywords::min_properties(schema).is_some_and(|limit| usize_to_f64(object.len()) < limit)
        {
            return Ok(false);
        }
        if keywords::max_properties(schema).is_some_and(|limit| usize_to_f64(object.len()) > limit)
        {
            return Ok(false);
        }
        Ok(true)
    }

    fn check_additional_properties(
        &mut self,
        cx: &mut CheckContext,
        schema: &'s JsValue,
        additional: &'s JsValue,
        object: &JsObject,
    ) -> CheckResult {
        if self.mode == Mode::Compiled {
            if let Some(required) = can_additional_properties_fast(schema) {
                return Ok(object.len() == required);
            }
        }
        let regexp = self.regexps.unicode(&properties_pattern(schema))?;
        for (key, property_value) in object.entries() {
            if !regexp.test(key) && !self.check_property(cx, key, additional, property_value)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn check_array(
        &mut self,
        cx: &mut CheckContext,
        schema: &'s JsValue,
        items: &[JsValue],
    ) -> CheckResult {
        let item_schemas = keywords::items(schema);
        if let (Some(additional), Some(Items::Sized(tuple))) =
            (keywords::additional_items(schema), item_schemas)
        {
            if !self.check_indexed(
                cx,
                items
                    .iter()
                    .enumerate()
                    .skip(tuple.len())
                    .map(|(index, item)| (index, (additional, item))),
            )? {
                return Ok(false);
            }
        }
        let contains = keywords::contains(schema);
        let min_contains = keywords::min_contains(schema);
        if let Some(contains) = contains.filter(|_| min_contains != Some(0.0)) {
            if self.count_contains(cx, contains, items, /*add_index*/ true)? <= 0.0 {
                return Ok(false);
            }
        }
        let prefix_items = keywords::prefix_items(schema);
        if keyword_failed(item_schemas, |item_schemas| {
            self.check_items(
                cx,
                prefix_items.map_or(0, <[JsValue]>::len),
                item_schemas,
                items,
            )
        })? {
            return Ok(false);
        }
        if keyword_failed(
            keywords::max_contains(schema).zip(contains),
            |(limit, contains)| {
                self.count_contains(cx, contains, items, /*add_index*/ false)
                    .map(|count| count <= limit)
            },
        )? {
            return Ok(false);
        }
        if keywords::max_items(schema).is_some_and(|limit| usize_to_f64(items.len()) > limit) {
            return Ok(false);
        }
        if keyword_failed(min_contains.zip(contains), |(limit, contains)| {
            self.count_contains(cx, contains, items, /*add_index*/ true)
                .map(|count| count >= limit)
        })? {
            return Ok(false);
        }
        if keywords::min_items(schema).is_some_and(|limit| usize_to_f64(items.len()) < limit) {
            return Ok(false);
        }
        if let Some(prefix) = prefix_items {
            if !self.check_indexed(cx, prefix.iter().zip(items).enumerate())? {
                return Ok(false);
            }
        }
        if keywords::unique_items(schema) == Some(true) {
            let mut hashes: Vec<u64> = items.iter().map(hash).collect();
            hashes.sort_unstable();
            hashes.dedup();
            if hashes.len() != items.len() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// One positional check: the item schema passes and the index is added.
    fn check_index(
        &mut self,
        cx: &mut CheckContext,
        item_schema: &'s JsValue,
        index: usize,
        item: &JsValue,
    ) -> CheckResult {
        cx.push();
        let result = self.check_schema(cx, item_schema, item);
        cx.finish_child(result, |parent| parent.add_index(index))
    }

    /// Runs [`Engine::check_index`] over `(index, (schema, item))` triples; the
    /// first failure stops the run.
    fn check_indexed<'a, I>(&mut self, cx: &mut CheckContext, checks: I) -> CheckResult
    where
        I: Iterator<Item = (usize, (&'s JsValue, &'a JsValue))>,
    {
        for (index, (item_schema, item)) in checks {
            if !self.check_index(cx, item_schema, index, item)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn check_items(
        &mut self,
        cx: &mut CheckContext,
        offset: usize,
        item_schemas: Items<'s>,
        items: &[JsValue],
    ) -> CheckResult {
        match item_schemas {
            Items::Sized(tuple) => self.check_indexed(cx, tuple.iter().zip(items).enumerate()),
            Items::Unsized(item_schema) => self.check_indexed(
                cx,
                items
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .map(|(index, item)| (index, (item_schema, item))),
            ),
        }
    }

    /// `G.Counted(value, item => CheckSchema(contains, item) [&& AddIndex])`.
    pub(crate) fn count_contains(
        &mut self,
        cx: &mut CheckContext,
        contains: &'s JsValue,
        items: &[JsValue],
        add_index: bool,
    ) -> Result<f64, JsError> {
        let mut count = 0.0;
        for (index, item) in items.iter().enumerate() {
            if self.check_schema(cx, contains, item)? {
                count += 1.0;
                if add_index {
                    cx.add_index(index);
                }
            }
        }
        Ok(count)
    }

    fn check_string(&self, schema: &'s JsValue, text: &str) -> CheckResult {
        if keywords::max_length(schema).is_some_and(|limit| !is_max_length(text, limit)) {
            return Ok(false);
        }
        if keywords::min_length(schema).is_some_and(|limit| !is_min_length(text, limit)) {
            return Ok(false);
        }
        if keywords::format(schema).is_some_and(|name| !format::test(name, text)) {
            return Ok(false);
        }
        if keyword_failed(keywords::pattern(schema), |pattern| {
            self.regexps
                .unicode(pattern)
                .map(|regexp| regexp.test(text))
        })? {
            return Ok(false);
        }
        Ok(true)
    }

    fn check_unevaluated_items(
        &mut self,
        cx: &mut CheckContext,
        unevaluated: &'s JsValue,
        items: &[JsValue],
    ) -> CheckResult {
        let depth = cx.depth();
        for (index, item) in items.iter().enumerate() {
            if !cx.evaluated_at(depth).indices.contains(&index)
                && !self.check_schema(cx, unevaluated, item)?
            {
                return Ok(false);
            }
            cx.add_index(index);
        }
        Ok(true)
    }

    fn check_unevaluated_properties(
        &mut self,
        cx: &mut CheckContext,
        unevaluated: &'s JsValue,
        value: &JsValue,
    ) -> CheckResult {
        let depth = cx.depth();
        for (key, property_value) in instance_entries(value) {
            if cx.evaluated_at(depth).keys.contains(key.as_ref()) {
                continue;
            }
            if !self.check_schema(cx, unevaluated, property_value)? {
                return Ok(false);
            }
            cx.add_key(&key);
        }
        Ok(true)
    }
}

/// The number keywords (`exclusiveMaximum`, `exclusiveMinimum`, `maximum`,
/// `minimum`, `multipleOf`) for a finite number. The table lives with the
/// `Errors` side that reports the same keywords in the same order.
pub(crate) fn check_number(schema: &JsValue, number: f64) -> bool {
    super::errors::NUMBER_LIMITS
        .iter()
        .all(|(_, limit_of, _, passes)| limit_of(schema).is_none_or(|limit| passes(number, limit)))
        && keywords::multiple_of(schema).is_none_or(|divisor| is_multiple_of(number, divisor))
}
