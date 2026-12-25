use super::context::CheckContext;
use super::engine::{
  can_additional_properties_fast, const_matches, instance_entries, is_max_length, is_min_length,
  is_multiple_of, properties_pattern, ref_target, type_mismatch, unique_items_pass, Engine, Mode,
  RefTarget,
};
use super::format;
use super::js_value::{usize_to_f64, JsError, JsObject, JsValue, TRUE_SCHEMA};
use super::keywords::{self, Items};
use super::resolve::Resolved;
use super::stack::RefScope;

type CheckResult = Result<bool, JsError>;

fn keyword_failed<T>(keyword: Option<T>, check: impl FnOnce(T) -> CheckResult) -> CheckResult {
  keyword.map_or(Ok(false), |keyword| check(keyword).map(|passed| !passed))
}

impl<'s> Engine<'_, 's> {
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
    let passed = if let JsValue::Object(object) = value {
      self.check_object(cx, schema, value, object)
    } else if let JsValue::Array(items) = value {
      self.check_array(cx, schema, items)
    } else if let JsValue::String(text) = value {
      self.check_string(schema, text)
    } else if let JsValue::Number(number) = value {
      Ok(!number.is_finite() || check_number(schema, *number))
    } else {
      Ok(true)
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
    if let (Some(unevaluated), JsValue::Array(items)) = (keywords::unevaluated_items(schema), value)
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
    if keywords::required(schema)
      .is_some_and(|required| !keywords::strings(required).all(|key| object.has_property_key(key)))
    {
      return Ok(false);
    }
    if keyword_failed(keywords::additional_properties(schema), |additional| {
      self.check_additional_properties(cx, schema, additional, object)
    })? {
      return Ok(false);
    }
    for (_, dependency) in [
      keywords::dependencies(schema),
      keywords::dependent_required(schema),
      keywords::dependent_schemas(schema),
    ]
    .into_iter()
    .flat_map(|members| keywords::active_dependencies(members, object))
    {
      let holds = if let JsValue::Array(keys) = dependency {
        keywords::strings(keys).all(|key| object.has_property_key(key))
      } else {
        self.check_schema(cx, dependency, value)?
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
    if keywords::min_properties(schema).is_some_and(|limit| usize_to_f64(object.len()) < limit) {
      return Ok(false);
    }
    if keywords::max_properties(schema).is_some_and(|limit| usize_to_f64(object.len()) > limit) {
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
        self
          .count_contains(cx, contains, items, /*add_index*/ false)
          .map(|count| count <= limit)
      },
    )? {
      return Ok(false);
    }
    if keywords::max_items(schema).is_some_and(|limit| usize_to_f64(items.len()) > limit) {
      return Ok(false);
    }
    if keyword_failed(min_contains.zip(contains), |(limit, contains)| {
      self
        .count_contains(cx, contains, items, /*add_index*/ true)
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
    Ok(unique_items_pass(schema, items))
  }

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
      self
        .regexps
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

pub(crate) fn check_number(schema: &JsValue, number: f64) -> bool {
  super::errors::NUMBER_LIMITS
    .iter()
    .all(|(_, limit_of, _, passes)| limit_of(schema).is_none_or(|limit| passes(number, limit)))
    && keywords::multiple_of(schema).is_none_or(|divisor| is_multiple_of(number, divisor))
}
