#![allow(clippy::double_must_use)]

use std::fmt;
use std::sync::Arc;

use futures::future::{join_all, BoxFuture};

use crate::error::ChordError;

use super::host::Facet;

type Dispose = Arc<dyn Fn() -> BoxFuture<'static, Result<(), ChordError>> + Send + Sync>;

#[derive(Clone)]
pub struct LoadedFacets {
  pub facets: Vec<Arc<dyn Facet>>,
  dispose: Dispose,
}

impl LoadedFacets {
  pub fn new<F>(facets: Vec<Arc<dyn Facet>>, dispose: F) -> Self
  where
    F: Fn() -> BoxFuture<'static, Result<(), ChordError>> + Send + Sync + 'static,
  {
    Self {
      facets,
      dispose: Arc::new(dispose),
    }
  }

  #[must_use]
  pub fn dispose(&self) -> BoxFuture<'static, Result<(), ChordError>> {
    (self.dispose)()
  }
}

impl fmt::Debug for LoadedFacets {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_list()
      .entries(self.facets.iter().map(|facet| facet.id()))
      .finish()
  }
}

pub trait FacetLoader: Send + Sync {
  fn load(&self) -> BoxFuture<'static, Result<LoadedFacets, ChordError>>;
}

pub(crate) async fn dispose_loaded_facets(loaded: &[LoadedFacets]) -> Vec<ChordError> {
  join_all(loaded.iter().map(LoadedFacets::dispose))
    .await
    .into_iter()
    .filter_map(Result::err)
    .collect()
}
