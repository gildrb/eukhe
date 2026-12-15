//! Built-in model catalog subsystem for Eukhe. Fully local: nothing here
//! touches the network.
//!
//! Port of the TS catalog client's local layers:
//! - `packages/ai/src/model-catalog.ts` (strict model catalog schema) ->
//!   [`schema`]
//! - `packages/ai/src/model-compat-schema.ts` -> [`compat`]
//! - `packages/coding-agent/src/core/provider-model-catalog.ts` (transport
//!   pinning) -> [`pinning`]
//! - `packages/coding-agent/src/core/bundled-model-catalog.ts` -> [`bundled`]
//!
//! The packaged `models.bundled.json` (generated at build time by
//! `.github/scripts/release/models_dev.py` from the pinned models.dev snapshot in
//! `crates/eukhe-models/catalog`: the models.dev models the compiled
//! catalog lacks) and the compiled pi-ai table in `eukhe-ai` (converted by
//! [`pi_ai_model`]) are the two sources of the built-in catalog;
//! [`ModelCatalog`] serves their union ([`effective::effective_catalog`]: no
//! source hides a model the other has; the bundled entry wins the fields it
//! states). Catalog-reported metrics (`int`, `tps`) live in
//! `catalog/model-metrics.tsv`, keyed by exact `(provider, id)`, and are
//! attached to the built-in models after the union; models outside the
//! table keep both absent. Everything the catalog can do is select among
//! transports the client compiled in; it can never introduce a transport or
//! change what a request sends.
//!
//! Ownership: eukhe-models depends on eukhe-ai (compiled transport
//! templates) and eukhe-types (shared `Model`).

pub mod bundled;
pub mod compat;
pub mod effective;
mod metrics;
pub mod overlay;
pub mod pi_ai_model;
pub mod pinning;
pub mod schema;
pub mod transports;

mod chain;

pub use chain::ModelCatalog;
pub use eukhe_types::ai::Model;
