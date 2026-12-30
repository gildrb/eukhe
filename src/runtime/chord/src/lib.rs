pub mod context;
pub mod delta;
pub mod json;

mod api;
mod callback;
mod error;
mod facets;
mod services;
mod sync;
mod task;
#[cfg(test)]
mod tests;
mod types;

pub use api::{
  combine_facet_loaders, create_facet_host, create_static_facet_loader, define_local_service,
  define_service, FacetHost,
};
pub use callback::{AsyncCallback, Closer, Disposer, Outcome};
pub use delta::Draft;
pub use error::{AggregateError, BoxError, ChordError, ErrorReporter};
pub use facets::host::{
  define_facet, Facet, FacetEnvironment, FacetOptions, RemoteServiceSource,
  RemoteServiceSourceOpenOptions, ServiceImplementation, ServiceSpawner,
};
pub use facets::loader::{FacetLoader, LoadedFacets};
pub use json::{copy_json, is_json_value, JsonValue};
pub use services::consumer::{
  create_remote_service_binding, RemoteServiceBinding, RemoteServiceBindingOptions, RemoteServices,
  ServiceObserver,
};
pub use services::dispatch::{MethodFuture, RemoteServiceObject, ServiceMember, ServiceObject};
pub use services::errors::{
  is_remote_service_error_code, RemoteServiceError, RemoteServiceErrorCode,
  REMOTE_SERVICE_ERROR_CODES,
};
pub use services::handle::{AccessGuard, ServiceHandle, ServiceMemberHandle};
pub use services::provider::{
  create_remote_service_endpoint, ProviderSubscription, RemoteServiceEndpoint,
  RemoteServiceProvider, ServiceProviderDefinition, ServiceUpdatePublisher,
};
pub use services::state::{
  replicated_state, replicated_state_from_source, AttachedReplicatedState, MutableReplicatedState,
};
pub use services::state_codec::{
  create_service_state_decoder, create_service_state_encoder, ServiceStateDecoder,
  ServiceStateEncoder,
};
pub use services::state_internals::{ReplicatedStateRef, ReplicatedStateSnapshot};
pub use services::wire::{
  catalogue_json, create_service_catalogue_call, create_service_subscribe_call,
  create_service_unsubscribe_call, decode_service_control_call, parse_service_call,
  parse_service_catalogue, parse_service_provider_update, parse_service_subscription_snapshot,
  parse_wire_service_provider_update, parse_wire_service_subscription_snapshot, ServiceControlCall,
  ServiceOp, WireServiceInstanceSnapshot, WireServiceMemberSnapshot, WireServiceProviderUpdate,
  WireServiceSubscriptionSnapshot,
};
pub use types::{
  DeliveryKind, RemoteServiceTransport, ReplicatedState, ReplicatedStateDelivery,
  ReplicatedStateSource, ReplicatedStateSourceAttachment, ReplicatedStateSourceFrame,
  ReplicatedStateSourceOptions, ReplicatedStateSourceSnapshot, Service, ServiceCall,
  ServiceCatalogueEntry, ServiceInstanceAddress, ServiceInstanceSnapshot, ServiceMemberSnapshot,
  ServiceMode, ServiceProviderUpdate, ServiceSubscription, ServiceSubscriptionSnapshot,
  ServiceToken, ServiceUpdateListener, SourceFrameListener, StateListener,
};
