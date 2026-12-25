use std::borrow::Cow;

use url::Url;

use super::js_value::{
  decode_uri_component, is_unsafe_property_key, usize_to_f64, JsError, JsValue, NativeFunction,
};
use super::keywords;
use crate::utils::js::array_index_key;

/// `Resolve.DefaultBase`.
pub(crate) const DEFAULT_BASE: &str = "https://json-schema.org";

/// A value a reference can resolve to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Resolved<'s> {
  /// A value inside the schema document.
  Value(&'s JsValue),
  /// A native function (an inherited member reached by name).
  Function,
  /// An array `length` reached by a JSON pointer.
  Number(f64),
}

impl<'s> Resolved<'s> {
  /// `value ?? fallback` treats `null` as absent.
  fn non_nullish(self) -> Option<Self> {
    if matches!(self, Self::Value(JsValue::Null)) {
      None
    } else {
      Some(self)
    }
  }

  /// The schema object, when this is one (`Schema.IsSchemaObject`).
  pub(crate) fn schema_object(self) -> Option<&'s JsValue> {
    if let Self::Value(value @ JsValue::Object(_)) = self {
      Some(value)
    } else {
      None
    }
  }
}

/// `new URL(input, base)`.
pub(crate) fn new_url(input: &str, base: &str) -> Result<Url, JsError> {
  Url::parse(base)
    .and_then(|base| base.join(input))
    .map_err(|_| JsError::invalid_url())
}

/// Both absent and empty fragments have an empty `url.hash`.
fn fragment(url: &Url) -> Option<&str> {
  url.fragment().filter(|fragment| !fragment.is_empty())
}

/// `new URL(base || '.', DefaultBase)`.
fn initial_base(base: &str) -> Result<Url, JsError> {
  new_url(if base.is_empty() { "." } else { base }, DEFAULT_BASE)
}

/// `Pointer.Indices(pointer)`.
fn pointer_indices(pointer: &str) -> impl Iterator<Item = Cow<'_, str>> {
  // Drop exactly the first empty segment, including the empty pointer.
  pointer
    .split('/')
    .skip(usize::from(pointer.is_empty() || pointer.starts_with('/')))
    .map(|index| {
      if index.contains('~') {
        Cow::Owned(index.replace("~1", "/").replace("~0", "~"))
      } else {
        Cow::Borrowed(index)
      }
    })
}

/// `Array.prototype` members other than `length` and `constructor`.
const ARRAY_METHODS: [&str; 38] = [
  "at",
  "concat",
  "copyWithin",
  "fill",
  "find",
  "findIndex",
  "findLast",
  "findLastIndex",
  "lastIndexOf",
  "pop",
  "push",
  "reverse",
  "shift",
  "unshift",
  "slice",
  "sort",
  "splice",
  "includes",
  "indexOf",
  "join",
  "keys",
  "entries",
  "values",
  "forEach",
  "filter",
  "flat",
  "flatMap",
  "map",
  "every",
  "some",
  "reduce",
  "reduceRight",
  "toReversed",
  "toSorted",
  "toSpliced",
  "with",
  "toLocaleString",
  "toString",
];

/// `GetIndex(index, value)`: a property read on an object or array.
fn pointer_index<'s>(index: &str, value: Resolved<'s>) -> Option<Resolved<'s>> {
  if is_unsafe_property_key(index) {
    return None;
  }
  if let Resolved::Value(JsValue::Object(object)) = value {
    return object
      .get_own(index)
      .map(Resolved::Value)
      .or_else(|| NativeFunction::inherited(index).map(|_| Resolved::Function));
  }
  if let Resolved::Value(JsValue::Array(items)) = value {
    if index == "length" {
      return Some(Resolved::Number(usize_to_f64(items.len())));
    }
    if let Some(position) = array_index_key(index) {
      return usize::try_from(position)
        .ok()
        .and_then(|position| items.get(position))
        .map(Resolved::Value);
    }
    return (ARRAY_METHODS.contains(&index) || NativeFunction::inherited(index).is_some())
      .then_some(Resolved::Function);
  }
  None
}

/// `Pointer.Get(value, pointer)`.
fn pointer_get<'s>(value: &'s JsValue, pointer: &str) -> Option<Resolved<'s>> {
  pointer_indices(pointer).try_fold(Resolved::Value(value), |current, index| {
    pointer_index(&index, current)
  })
}

/// The first `Some` of `results` in order; the first error propagates.
fn first_found<T, E>(
  results: impl IntoIterator<Item = Result<Option<T>, E>>,
) -> Result<Option<T>, E> {
  results
    .into_iter()
    .try_fold(None, |found, result| result.map(|value| found.or(value)))
}

fn find_dynamic_anchor<'s>(schema: &'s JsValue, name: &str) -> Option<&'s JsValue> {
  (keywords::dynamic_anchor(schema) == Some(name))
    .then_some(schema)
    .or_else(|| keywords::children(schema).find_map(|value| find_dynamic_anchor(value, name)))
}

fn schema_base<'a>(schema: &JsValue, base: &'a Url) -> Result<Cow<'a, Url>, JsError> {
  keywords::id(schema).map_or_else(
    || Ok(Cow::Borrowed(base)),
    |id| new_url(id, base.as_str()).map(Cow::Owned),
  )
}

fn find_base(schema: &JsValue, base: &Url, target: &JsValue) -> Result<Option<String>, JsError> {
  if std::ptr::eq(schema, target) {
    return Ok(Some(base.as_str().to_owned()));
  }
  let next_base = schema_base(schema, base)?;
  first_found(keywords::children(schema).map(|value| find_base(value, &next_base, target)))
}

fn match_id<'s>(
  schema: &'s JsValue,
  id: &str,
  base: &Url,
  reference: &Url,
) -> Result<Option<Resolved<'s>>, JsError> {
  let hash = fragment(reference);
  if hash.map_or_else(|| id.is_empty(), |name| id.strip_prefix('#') == Some(name)) {
    return Ok(Some(Resolved::Value(schema)));
  }
  let absolute = new_url(reference.as_str(), base.as_str())?;
  if base.path() == absolute.path() {
    return if hash.is_some() {
      match_hash(schema, reference)
    } else {
      Ok(Some(Resolved::Value(schema)))
    };
  }
  Ok(None)
}

fn match_anchor<'s>(
  schema: &'s JsValue,
  anchor: &str,
  base: &Url,
  reference: &Url,
) -> Result<Option<Resolved<'s>>, JsError> {
  let absolute_anchor = new_url(&format!("#{anchor}"), base.as_str())?;
  let absolute_reference = new_url(reference.as_str(), base.as_str())?;
  Ok((absolute_anchor.as_str() == absolute_reference.as_str()).then_some(Resolved::Value(schema)))
}

fn match_hash<'s>(schema: &'s JsValue, reference: &Url) -> Result<Option<Resolved<'s>>, JsError> {
  if reference.as_str().ends_with('#') {
    return Ok(Some(Resolved::Value(schema)));
  }
  let Some(fragment) = fragment(reference) else {
    return Ok(None);
  };
  let fragment = decode_uri_component(fragment)?;
  Ok(
    fragment
      .starts_with('/')
      .then(|| pointer_get(schema, &fragment))
      .flatten(),
  )
}

fn match_schema<'s>(
  schema: &'s JsValue,
  base: &Url,
  reference: &Url,
) -> Result<Option<Resolved<'s>>, JsError> {
  let candidates = [
    keywords::id(schema).map(|id| match_id(schema, id, base, reference)),
    keywords::anchor(schema).map(|anchor| match_anchor(schema, anchor, base, reference)),
    keywords::dynamic_anchor(schema).map(|anchor| match_anchor(schema, anchor, base, reference)),
  ]
  .into_iter()
  .flatten();
  first_found(candidates.chain(std::iter::once_with(|| match_hash(schema, reference))))
}

/// `FromValue`: every match is computed; the last one found wins.
fn from_value<'s>(
  schema: &'s JsValue,
  base: &Url,
  reference: &Url,
) -> Result<Option<Resolved<'s>>, JsError> {
  if let JsValue::Array(items) = schema {
    return items.iter().try_fold(None, |result, item| {
      from_value(item, base, reference).map(|found| found.or(result))
    });
  }
  if let JsValue::Object(object) = schema {
    let next_base = schema_base(schema, base)?;
    if let Some(found) = match_schema(schema, &next_base, reference)? {
      return Ok(Some(found));
    }
    return object
      .entries()
      .filter(|(key, _)| *key != "const" && *key != "enum")
      .try_fold(None, |result, (_, value)| {
        from_value(value, next_base.as_ref(), reference).map(|found| found.or(result))
      });
  }
  Ok(None)
}

/// `Resolve.Base(schema, base, target)`.
fn base_of(schema: &JsValue, base: &str, target: &JsValue) -> Result<Option<String>, JsError> {
  find_base(schema, &initial_base(base)?, target)
}

/// `Resolve.Ref(context, schema, base, ref, applySchemaId = false)` with an
/// empty context.
fn resolve<'s>(
  schema: Option<&'s JsValue>,
  base: &str,
  reference: &str,
) -> Result<Option<Resolved<'s>>, JsError> {
  resolve_with_url(schema, base, reference).map(|(target, _)| target)
}

fn resolve_with_url<'s>(
  schema: Option<&'s JsValue>,
  base: &str,
  reference: &str,
) -> Result<(Option<Resolved<'s>>, Url), JsError> {
  let resolved_base = initial_base(base)?;
  let initial_reference = new_url(reference, resolved_base.as_str())?;
  // RefContext: `reference in {}` holds for inherited Object.prototype names.
  if NativeFunction::inherited(reference).is_some_and(|_| !is_unsafe_property_key(reference)) {
    return Ok((Some(Resolved::Function), initial_reference));
  }
  let local = schema
    .map(|schema| from_value(schema, &resolved_base, &initial_reference))
    .transpose()?
    .flatten();
  // RefRemote never finds anything in an empty context.
  Ok((local.and_then(Resolved::non_nullish), initial_reference))
}

/// `Resolve.Resource`.
fn resource<'s>(
  schema: &'s JsValue,
  base: &str,
  reference: &str,
) -> Result<Option<&'s JsValue>, JsError> {
  Ok(
    resolve(Some(schema), base, reference)?
      .and_then(Resolved::schema_object)
      .filter(|found| keywords::id(found).is_some()),
  )
}

/// The traversal state `ResolveRef` reads (`Stack.#StackFrame`).
pub(crate) struct StackFrame<'a, 's> {
  pub(crate) root: &'s JsValue,
  pub(crate) ids: &'a [&'s JsValue],
  pub(crate) lexical_schema: &'s JsValue,
  pub(crate) lexical_base: String,
  pub(crate) resource_base: String,
  pub(crate) recursive_anchors: &'a [&'s JsValue],
  pub(crate) dynamic_anchors: &'a [&'s JsValue],
  pub(crate) in_retrieved_frame: bool,
}

/// A schema whose base comes from where it was found (`retrievedResource`).
pub(crate) struct RetrievedResource<'s> {
  pub(crate) target: &'s JsValue,
  pub(crate) base: String,
  pub(crate) root: &'s JsValue,
}

/// A `$ref` resolution with its scope side effects.
pub(crate) struct RefResult<'s> {
  pub(crate) schema: Option<Resolved<'s>>,
  pub(crate) retrieved_resource: Option<RetrievedResource<'s>>,
  /// `(target, resource)`: the enclosing `$id` resource to enter.
  pub(crate) resolved_resource: Option<(&'s JsValue, &'s JsValue)>,
}

fn legacy_retrieved_resource<'s>(
  frame: &StackFrame<'_, 's>,
  reference: &str,
  reference_base: &str,
  schema: &'s JsValue,
) -> Result<Option<RetrievedResource<'s>>, JsError> {
  let has_schema = matches!(frame.root, JsValue::Object(root) if root.has_own("$schema"));
  Ok(
    (reference.starts_with('#') && !has_schema)
      .then(|| base_of(frame.lexical_schema, reference_base, schema))
      .transpose()?
      .flatten()
      .filter(|target_base| target_base != reference_base)
      .map(|target_base| RetrievedResource {
        target: schema,
        base: target_base,
        root: frame.lexical_schema,
      }),
  )
}

/// `Resolve.ResolveRef`.
pub(crate) fn resolve_ref<'s>(
  frame: &StackFrame<'_, 's>,
  reference: &str,
) -> Result<RefResult<'s>, JsError> {
  let ref_root = if frame.in_retrieved_frame || reference.starts_with('#') {
    frame.lexical_schema
  } else {
    frame.root
  };
  let reference_base = frame.reference_base();
  let (schema, url) = resolve_with_url(Some(ref_root), reference_base, reference)?;
  let Some(target) = schema.and_then(Resolved::schema_object) else {
    return Ok(RefResult {
      schema,
      retrieved_resource: None,
      resolved_resource: None,
    });
  };
  let canonical = canonical_href(&url);
  let is_remote = canonical != frame.resource_base;
  // RemoteRetrievedResource needs a context entry; only the legacy lookup applies.
  let retrieved_resource = legacy_retrieved_resource(frame, reference, reference_base, target)?;
  let resolved_resource = if is_remote && keywords::id(target).is_none() {
    resource(frame.root, reference_base, canonical)?
      .filter(|found| !frame.ids.iter().any(|id| std::ptr::eq(*id, *found)))
      .map(|found| (target, found))
  } else {
    None
  };
  Ok(RefResult {
    schema,
    retrieved_resource,
    resolved_resource,
  })
}

/// `url.href.split('#')[0]`.
fn canonical_href(url: &Url) -> &str {
  url
    .as_str()
    .split_once('#')
    .map_or(url.as_str(), |(href, _)| href)
}

/// `Resolve.ResolveRecursiveRef`.
pub(crate) fn resolve_recursive_ref<'s>(
  frame: &StackFrame<'_, 's>,
  reference: &str,
) -> Result<Option<Resolved<'s>>, JsError> {
  let ref_root = if keywords::is_recursive_anchor_true(frame.lexical_schema) {
    frame.recursive_anchors.first().copied()
  } else {
    Some(frame.lexical_schema)
  };
  resolve(ref_root, &frame.lexical_base, reference)
}

/// `Resolve.ResolveDynamicRef` / `Resolve.DynamicRef`.
pub(crate) fn resolve_dynamic_ref<'s>(
  frame: &StackFrame<'_, 's>,
  reference: &str,
) -> Result<Option<Resolved<'s>>, JsError> {
  let fragment_root = if reference.starts_with('#') {
    frame.lexical_schema
  } else {
    frame.root
  };
  let (fragment_target, url) =
    resolve_with_url(Some(fragment_root), &frame.lexical_base, reference)?;
  let fragment = fragment(&url);
  let find_anchor = |name: &str| {
    frame
      .dynamic_anchors
      .iter()
      .copied()
      .find(|anchor| keywords::dynamic_anchor(anchor) == Some(name))
  };
  let Some(fragment_target) = fragment_target else {
    let Some(name) = fragment.filter(|name| !name.starts_with('/')) else {
      return Ok(None);
    };
    let name = decode_uri_component(name)?;
    return Ok(
      find_anchor(&name)
        .or_else(|| find_dynamic_anchor(frame.root, &name))
        .map(Resolved::Value),
    );
  };
  let Some(target_anchor) = fragment_target
    .schema_object()
    .and_then(keywords::dynamic_anchor)
  else {
    return Ok(Some(fragment_target));
  };
  if fragment.is_some_and(|name| name.starts_with('/')) {
    return Ok(Some(fragment_target));
  }
  Ok(Some(
    find_anchor(target_anchor).map_or(fragment_target, Resolved::Value),
  ))
}

/// `new URL(base).href` and the `$id` chain applied on top of it.
pub(crate) fn apply_ids(base: &str, ids: &[&JsValue]) -> Result<String, JsError> {
  let mut href = Url::parse(base)
    .map_err(|_| JsError::invalid_url())?
    .as_str()
    .to_owned();
  for id in ids.iter().filter_map(|schema| keywords::id(schema)) {
    new_url(id, &href)?.as_str().clone_into(&mut href);
  }
  Ok(href)
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
