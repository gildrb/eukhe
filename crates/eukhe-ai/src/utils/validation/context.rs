//! `TypeBox`'s evaluation contexts (`schema/engine/_context.mjs`): the stack of
//! evaluated array indices and object keys `unevaluatedItems` /
//! `unevaluatedProperties` consult, plus the collected errors.
//!
//! The root is permanent. A loop reading unevaluated members captures its
//! frame by depth, even if a failed nested check leaves another frame on top.

use std::collections::HashSet;

use super::js_value::JsError;

#[derive(Default)]
pub(crate) struct Evaluated {
    pub(crate) indices: HashSet<usize>,
    pub(crate) keys: HashSet<String>,
}

/// `CheckContext`.
pub(crate) struct CheckContext {
    root: Evaluated,
    nested: Vec<Evaluated>,
}

impl CheckContext {
    pub(crate) fn new() -> Self {
        Self {
            root: Evaluated::default(),
            nested: Vec::new(),
        }
    }

    pub(crate) fn push(&mut self) {
        self.nested.push(Evaluated::default());
    }

    /// While a traversal holds a depth, each pop has a matching push inside
    /// that traversal. A failed child can leave a deeper top, never a shallower one.
    pub(crate) fn depth(&self) -> usize {
        self.nested.len()
    }

    /// Read the captured frame live: nested evaluations can still mark it.
    pub(crate) fn evaluated_at(&self, depth: usize) -> &Evaluated {
        depth
            .checked_sub(1)
            .map_or(&self.root, |index| &self.nested[index])
    }

    fn top(&mut self) -> &mut Evaluated {
        self.nested.last_mut().unwrap_or(&mut self.root)
    }

    pub(crate) fn add_index(&mut self, index: usize) {
        self.top().indices.insert(index);
    }

    pub(crate) fn add_key(&mut self, key: &str) {
        self.top().keys.insert(key.to_owned());
    }

    /// `Merge(results)`: each context's top frame into this top frame.
    pub(crate) fn merge(&mut self, results: impl IntoIterator<Item = Self>) {
        let top = self.top();
        for mut context in results {
            let other = context.nested.pop().unwrap_or(context.root);
            top.indices.extend(other.indices);
            top.keys.extend(other.keys);
        }
    }

    /// Only a successful child pops and records its key or index. A failure
    /// leaves the frame in place, including when a descendant leaked one.
    pub(crate) fn finish_child(
        &mut self,
        result: Result<bool, JsError>,
        record: impl FnOnce(&mut Self),
    ) -> Result<bool, JsError> {
        if matches!(result, Ok(true)) {
            self.nested.pop();
            record(self);
        }
        result
    }
}

/// `TypeBox` `Settings.maxErrors`.
const MAX_ERRORS: usize = 8;

/// One `TypeBox` validation error, localized with the `en_US` messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SchemaError {
    pub(crate) keyword: &'static str,
    pub(crate) instance_path: String,
    /// `params.requiredProperties` of a `required` error.
    pub(crate) required_properties: Vec<String>,
    pub(crate) message: String,
}

/// `ErrorContext`: a [`CheckContext`] that also collects errors, up to
/// `maxErrors` per context.
pub(crate) struct ErrorContext {
    pub(crate) check: CheckContext,
    pub(super) reports: Reports,
}

impl ErrorContext {
    pub(crate) fn new() -> Self {
        Self {
            check: CheckContext::new(),
            reports: Reports::default(),
        }
    }

    pub(crate) fn into_errors(self) -> Vec<SchemaError> {
        self.reports.0
    }
}

/// The ordered prefix that can be replayed into the enclosing context.
#[derive(Default)]
pub(super) struct Reports(Vec<SchemaError>);

impl Reports {
    pub(super) fn at_capacity(&self) -> bool {
        self.0.len() >= MAX_ERRORS
    }

    pub(super) fn record(&mut self, build: impl FnOnce() -> SchemaError) {
        if !self.at_capacity() {
            self.0.push(build());
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.0
            .extend(other.0.into_iter().take(MAX_ERRORS - self.0.len()));
    }
}
