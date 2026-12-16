//! `TypeBox`'s traversal scope tracker (`schema/engine/_stack.mjs`): `$id`
//! resources, `$recursiveAnchor`/`$dynamicAnchor` scopes, and the base URLs
//! references resolve against. Schema identity is pointer identity.

use super::js_value::{JsError, JsValue};
use super::keywords::{self, Reference};
use super::resolve::{self, Resolved, RetrievedResource, StackFrame, DEFAULT_BASE};

/// Direct references merge a fresh context on success. Anchors use the current one.
#[derive(Clone, Copy)]
pub(super) enum RefScope {
    Fresh,
    Scoped,
}

struct RetrievedFrame<'s> {
    schema: &'s JsValue,
    base: String,
    id_depth: usize,
    resource_depth: usize,
}

pub(crate) struct Stack<'s> {
    schema: &'s JsValue,
    ids: Vec<&'s JsValue>,
    resource_ids: Vec<&'s JsValue>,
    recursive_anchors: Vec<&'s JsValue>,
    dynamic_anchors: Vec<&'s JsValue>,
    retrieved_resources: Vec<RetrievedResource<'s>>,
    retrieved_frames: Vec<RetrievedFrame<'s>>,
    resolved_resources: Vec<(&'s JsValue, &'s JsValue)>,
    pending_resource: bool,
}

impl<'s> Stack<'s> {
    pub(crate) fn new(schema: &'s JsValue) -> Self {
        Self {
            schema,
            ids: Vec::new(),
            resource_ids: Vec::new(),
            recursive_anchors: Vec::new(),
            dynamic_anchors: Vec::new(),
            retrieved_resources: Vec::new(),
            retrieved_frames: Vec::new(),
            resolved_resources: Vec::new(),
            pending_resource: true,
        }
    }

    fn retrieved(&self, schema: &JsValue) -> Option<&RetrievedResource<'s>> {
        self.retrieved_resources
            .iter()
            .find(|retrieved| std::ptr::eq(retrieved.target, schema))
    }

    /// `Stack.LexicalBaseURL()`.
    pub(crate) fn lexical_base_url(&self) -> Result<String, JsError> {
        let (base, _, ids) = self.lexical_scope();
        resolve::apply_ids(base, ids)
    }

    /// `Stack.Push(schema)`. (`$anchor` scopes are tracked by `TypeBox` but never read.)
    pub(crate) fn push(&mut self, schema: &'s JsValue) {
        if !keywords::is_schema_object(schema) {
            return;
        }
        if keywords::id(schema).is_some() {
            self.register_resource(schema);
        }
        if keywords::is_recursive_anchor_true(schema) {
            self.recursive_anchors.push(schema);
        }
        if keywords::dynamic_anchor(schema).is_some() {
            self.dynamic_anchors.push(schema);
        }
        if let Some(retrieved) = self.retrieved(schema) {
            let frame = RetrievedFrame {
                schema: retrieved.root,
                base: retrieved.base.clone(),
                id_depth: self.ids.len(),
                resource_depth: self.resource_ids.len(),
            };
            self.retrieved_frames.push(frame);
        }
    }

    /// `Stack.Pop(schema)`.
    pub(crate) fn pop(&mut self, schema: &'s JsValue) {
        if !keywords::is_schema_object(schema) {
            return;
        }
        if keywords::id(schema).is_some() {
            self.unregister_resource(schema);
        }
        if keywords::is_recursive_anchor_true(schema) {
            self.recursive_anchors.pop();
        }
        if keywords::dynamic_anchor(schema).is_some() {
            self.dynamic_anchors.pop();
        }
        if self.retrieved(schema).is_some() {
            self.retrieved_frames.pop();
        }
        self.exit_resolved_resource(schema);
    }

    pub(super) fn resolve(
        &mut self,
        reference: Reference<'_>,
    ) -> Result<(RefScope, Option<Resolved<'s>>), JsError> {
        let frame = self.stack_frame()?;
        let target = match reference {
            Reference::Direct(name) => {
                let result = resolve::resolve_ref(&frame, name)?;
                return Ok((RefScope::Fresh, self.register_resolution(result)));
            }
            Reference::Recursive(name) => resolve::resolve_recursive_ref(&frame, name)?,
            Reference::Dynamic(name) => resolve::resolve_dynamic_ref(&frame, name)?,
        };
        self.pending_resource |= target.is_some();
        Ok((RefScope::Scoped, target))
    }

    fn register_resolution(&mut self, result: resolve::RefResult<'s>) -> Option<Resolved<'s>> {
        self.pending_resource |= result.schema.is_some();
        if let Some((target, resource)) = result.resolved_resource {
            self.register_resource(resource);
            self.resolved_resources.push((target, resource));
        }
        if let Some(retrieved) = result.retrieved_resource {
            match self
                .retrieved_resources
                .iter_mut()
                .find(|existing| std::ptr::eq(existing.target, retrieved.target))
            {
                Some(existing) => *existing = retrieved,
                None => self.retrieved_resources.push(retrieved),
            }
        }
        result.schema
    }

    fn stack_frame(&self) -> Result<StackFrame<'_, 's>, JsError> {
        let (base, root, ids) = self.lexical_scope();
        let lexical_base = resolve::apply_ids(base, ids)?;
        let retrieved = self.retrieved_frames.last();
        let depth = retrieved.map_or(0, |frame| frame.resource_depth);
        let resources = self.resource_ids.get(depth..).unwrap_or_default();
        let resource_base = resolve::apply_ids(base, resources)?;
        Ok(StackFrame {
            root: self.schema,
            ids: &self.ids,
            lexical_schema: ids.last().copied().unwrap_or(root),
            lexical_base,
            resource_base,
            recursive_anchors: &self.recursive_anchors,
            dynamic_anchors: &self.dynamic_anchors,
            in_retrieved_frame: retrieved.is_some(),
        })
    }

    /// Only IDs pushed inside the current retrieval contribute to its lexical base.
    fn lexical_scope(&self) -> (&str, &'s JsValue, &[&'s JsValue]) {
        match self.retrieved_frames.last() {
            Some(frame) => (
                &frame.base,
                frame.schema,
                self.ids.get(frame.id_depth..).unwrap_or_default(),
            ),
            None => (DEFAULT_BASE, self.schema, &self.ids),
        }
    }

    fn register_resource(&mut self, schema: &'s JsValue) {
        self.ids.push(schema);
        let is_resource = self.pending_resource;
        self.pending_resource = false;
        if is_resource {
            self.resource_ids.push(schema);
        }
        Self::resource_anchors(schema, &mut |anchor| {
            self.dynamic_anchors.push(anchor);
        });
    }

    fn unregister_resource(&mut self, schema: &'s JsValue) {
        self.ids.pop();
        if self
            .resource_ids
            .last()
            .is_some_and(|last| std::ptr::eq(*last, schema))
        {
            self.resource_ids.pop();
        }
        Self::resource_anchors(schema, &mut |_| {
            self.dynamic_anchors.pop();
        });
    }

    /// Visits the `$dynamicAnchor`s of a resource, stopping at nested `$id`s.
    fn resource_anchors(schema: &'s JsValue, visit: &mut impl FnMut(&'s JsValue)) {
        for child in keywords::children(schema) {
            if keywords::id(child).is_some() {
                continue;
            }
            if keywords::dynamic_anchor(child).is_some() {
                visit(child);
            }
            Self::resource_anchors(child, visit);
        }
    }

    fn exit_resolved_resource(&mut self, target: &'s JsValue) {
        let Some(position) = self
            .resolved_resources
            .iter()
            .position(|(entry, _)| std::ptr::eq(*entry, target))
        else {
            return;
        };
        let (_, resource) = self.resolved_resources.remove(position);
        self.unregister_resource(resource);
    }
}

impl StackFrame<'_, '_> {
    /// Only direct references need to choose between the two bases.
    pub(super) fn reference_base(&self) -> &str {
        if !self.in_retrieved_frame
            && self
                .ids
                .last()
                .and_then(|schema| keywords::id(schema))
                .is_some_and(|id| !has_scheme(id))
        {
            &self.lexical_base
        } else {
            &self.resource_base
        }
    }
}

/// `/^[A-Za-z][A-Za-z0-9+.-]*:/.test(id)`.
fn has_scheme(id: &str) -> bool {
    let mut chars = id.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}
