use std::fmt;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use futures::FutureExt;

use crate::error::{collected, ChordError};
use crate::facets::host::{Facet, FacetKernel, FacetOptions};
use crate::facets::loader::{dispose_loaded_facets, FacetLoader, LoadedFacets};
use crate::services::provider::RemoteServiceProvider;
use crate::types::{Service, ServiceToken};

#[derive(Clone)]
pub struct FacetHost {
  kernel: FacetKernel,
  services: RemoteServiceProvider,
}

impl FacetHost {
  #[must_use]
  pub fn services(&self) -> &RemoteServiceProvider {
    &self.services
  }

  /// # Errors
  pub async fn reload(&self, facets: Vec<Arc<dyn Facet>>) -> Result<(), ChordError> {
    self.kernel.reload(facets).await
  }

  /// # Errors
  pub async fn dispose(&self) -> Result<(), ChordError> {
    self.kernel.dispose().await
  }
}

impl fmt::Debug for FacetHost {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("FacetHost")
      .field("catalogue", &self.services.catalogue())
      .finish_non_exhaustive()
  }
}

/// # Errors
pub async fn create_facet_host(options: FacetOptions) -> Result<FacetHost, ChordError> {
  let kernel = FacetKernel::new(options)?;
  kernel.activate().await?;
  let services = kernel.provider()?;
  Ok(FacetHost { kernel, services })
}

struct StaticFacetLoader {
  facets: Vec<Arc<dyn Facet>>,
}

impl FacetLoader for StaticFacetLoader {
  fn load(&self) -> BoxFuture<'static, Result<LoadedFacets, ChordError>> {
    let loaded = LoadedFacets::new(self.facets.clone(), || {
      futures::future::ready(Ok(())).boxed()
    });
    futures::future::ready(Ok(loaded)).boxed()
  }
}

#[must_use]
pub fn create_static_facet_loader(facets: Vec<Arc<dyn Facet>>) -> Arc<dyn FacetLoader> {
  Arc::new(StaticFacetLoader { facets })
}

struct CombinedFacetLoader {
  loaders: Vec<Arc<dyn FacetLoader>>,
}

impl FacetLoader for CombinedFacetLoader {
  fn load(&self) -> BoxFuture<'static, Result<LoadedFacets, ChordError>> {
    let loaders = self.loaders.clone();
    async move {
      let mut loaded: Vec<LoadedFacets> = Vec::new();
      for loader in &loaders {
        match loader.load().await {
          Ok(generation) => loaded.push(generation),
          Err(error) => {
            loaded.reverse();
            let cleanup = dispose_loaded_facets(&loaded).await;
            return Err(error.with_cleanup(cleanup, "Facet loading and cleanup failed"));
          }
        }
      }
      let facets = loaded
        .iter()
        .flat_map(|generation| generation.facets.iter().cloned())
        .collect();
      let disposed = Mutex::new(false);
      Ok(LoadedFacets::new(facets, move || {
        let first = !std::mem::replace(&mut *crate::sync::lock(&disposed), true);
        let reversed: Vec<LoadedFacets> = loaded.iter().rev().cloned().collect();
        async move {
          if !first {
            return Ok(());
          }
          collected(
            dispose_loaded_facets(&reversed).await,
            "Failed to dispose loaded facets",
          )
        }
        .boxed()
      }))
    }
    .boxed()
  }
}

#[must_use]
pub fn combine_facet_loaders(loaders: Vec<Arc<dyn FacetLoader>>) -> Arc<dyn FacetLoader> {
  Arc::new(CombinedFacetLoader { loaders })
}

fn service_token(id: &str, local: bool) -> Result<ServiceToken, ChordError> {
  if id.is_empty() {
    return Err(ChordError::type_error("Service ID must not be empty"));
  }
  if id.starts_with("$chord.") {
    return Err(ChordError::type_error(
      "Service IDs beginning with $chord. are reserved",
    ));
  }
  Ok(ServiceToken::new(id, local))
}

/// # Errors
pub fn define_service<T>(id: &str) -> Result<Service<T>, ChordError> {
  service_token(id, false).map(Service::new)
}

/// # Errors
pub fn define_local_service<T>(id: &str) -> Result<Service<T>, ChordError> {
  service_token(id, true).map(Service::new)
}
