//! The slice of the compat rule cascade the catalog axes here read: rules
//! are conjunctions over `(class, provider, api, family, revision, models)`,
//! and per axis the matching rule with the greatest `(model-selector
//! exactness, constrained-dimension count, priority)` wins. Upstream
//! constraints and `token` model selectors are not ported: no rule on these
//! axes uses them.

use super::ModelRef;
use super::revision::{RevisionTerm, revision_satisfies};
use super::taxonomy::{ModelIdentity, classify_model, glob_match, unknown};

/// Each model-constrained rule in the catalog selects a single id or glob.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ModelSelector {
    /// The whole target id, case-sensitive.
    Exact(&'static str),
    /// A `*` glob over the lowercased target id.
    Glob(&'static str),
}

/// A compiled cascade rule's selector; `None` leaves a dimension open.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Selector {
    pub(crate) class: Option<&'static str>,
    pub(crate) providers: Option<&'static [&'static str]>,
    pub(crate) apis: Option<&'static [&'static str]>,
    pub(crate) family: Option<&'static str>,
    pub(crate) revision: Option<&'static [RevisionTerm]>,
    pub(crate) model: Option<ModelSelector>,
    pub(crate) priority: i32,
}

impl Selector {
    /// A rule matching every target, to be narrowed with struct update syntax.
    pub(crate) const ANY: Self = Self {
        class: None,
        providers: None,
        apis: None,
        family: None,
        revision: None,
        model: None,
        priority: 0,
    };

    fn dimensions(&self) -> usize {
        [
            self.class.is_some(),
            self.providers.is_some(),
            self.apis.is_some(),
            self.family.is_some(),
            self.revision.is_some(),
            self.model.is_some(),
        ]
        .into_iter()
        .filter(|&constrained| constrained)
        .count()
    }

    /// `(exactness, dimensions, priority)` when the rule matches `target`.
    fn rank(&self, target: &Target<'_>) -> Option<(u8, usize, i32)> {
        if self
            .class
            .is_some_and(|class| class != target.identity.class)
            || self
                .providers
                .is_some_and(|providers| !providers.contains(&target.model.provider))
            || self
                .apis
                .is_some_and(|apis| !apis.contains(&target.model.api))
            || self
                .family
                .is_some_and(|family| Some(family) != target.identity.family)
        {
            return None;
        }
        if let Some(terms) = self.revision
            && !revision_satisfies(target.identity.revision?, terms)
        {
            return None;
        }
        let exactness = match self.model {
            None => 0,
            Some(ModelSelector::Exact(id)) => (id == target.model.id).then_some(2)?,
            Some(ModelSelector::Glob(glob)) => {
                glob_match(glob, &target.model.id.to_lowercase()).then_some(1)?
            }
        };
        Some((exactness, self.dimensions(), self.priority))
    }
}

/// The structured target a cascade resolves: a model id classified on its
/// host, carried by a wire API.
pub(crate) struct Target<'a> {
    model: ModelRef<'a>,
    identity: ModelIdentity,
}

impl<'a> Target<'a> {
    /// The image-tokenization and thinking-replay target: the id's
    /// lenient identity on its host, or an unclassified target when the id
    /// is empty.
    pub(crate) fn new(model: ModelRef<'a>) -> Self {
        let identity = if model.id.is_empty() {
            unknown()
        } else {
            classify_model(model.provider, model.id)
        };
        Self { model, identity }
    }
}

/// The winning value of one axis among `rules`. The reference implementation
/// throws on an equal-rank contest; the checked-in rules never produce one,
/// and the first declared rule would hold here.
pub(crate) fn resolve_axis<'r, T>(
    rules: &'r [(Selector, T)],
    target: &Target<'_>,
) -> Option<&'r T> {
    let mut winner: Option<((u8, usize, i32), &'r T)> = None;
    for (selector, value) in rules {
        let Some(rank) = selector.rank(target) else {
            continue;
        };
        if winner.is_none_or(|(held, _)| held < rank) {
            winner = Some((rank, value));
        }
    }
    winner.map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bedrock_and_gateway_ids_keep_their_lineage() {
        let target = Target::new(ModelRef {
            id: "us.anthropic.claude-opus-4-7-v1:0",
            provider: "amazon-bedrock",
            api: "bedrock-converse-stream",
        });
        assert_eq!(target.identity.class, "anthropic");
        assert_eq!(target.identity.family, Some("opus"));
        assert_eq!(target.identity.revision, Some([4, 7, 0]));
    }
}
