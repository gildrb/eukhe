use std::fmt;
use std::future::Future;
use std::sync::Arc;

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{
  AssistantImages, AssistantMessage, AssistantMessageEvent, ClassifierContext, ClassifierModel,
  ClassifierResult, Context, DeferredHandle, DiagnosticKind, ImageModel, ImagesContext, Model,
  ProviderEnv, ProviderHeaders, StreamFailureKind,
};
use futures::future::BoxFuture;
use futures::StreamExt;

use super::collection::{models_error, Models};
use super::provider::Provider;
use super::{merge_headers, CatalogModel};
use crate::api::lazy::{watched_lazy_stream, StreamWatch};
use crate::auth::{
  refresh_stored_oauth_credential, AuthOperationOptions, AuthResolutionOverrides, Credential,
};
use crate::types::{
  ClassifierOptions, DeferredCancelOptions, DeferredFetchOptions, ImagesOptions,
  ProviderRequestOptions, ProviderStreamOptions, RequestAccount, SimpleStreamOptions,
};
use crate::utils::abort::operation_signal;
use crate::utils::diagnostics::Thrown;
use crate::utils::event_stream::{AssistantMessageEventStream, StreamCancellation};
use crate::utils::model_operations::{
  assert_classifier_input_supported, classifier_error_result, image_error_result,
};
use crate::utils::models_error::ModelsErrorCode;
use crate::utils::stream_idle::StreamIdle;
use crate::utils::stream_repeat::StreamRepeat;
use crate::utils::transcript::normalize_context;

pub type TransformHeadersFn =
  Arc<dyn Fn(ProviderHeaders) -> BoxFuture<'static, Result<ProviderHeaders, Thrown>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct ModelsRequestOptions<O> {
  pub options: O,
  pub transform_headers: Option<TransformHeadersFn>,
}

impl<O: fmt::Debug> fmt::Debug for ModelsRequestOptions<O> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ModelsRequestOptions")
      .field("options", &self.options)
      .field("transform_headers", &self.transform_headers.is_some())
      .finish()
  }
}

impl<O> From<O> for ModelsRequestOptions<O> {
  fn from(options: O) -> Self {
    Self {
      options,
      transform_headers: None,
    }
  }
}

pub type ModelsApiStreamOptions = ModelsRequestOptions<ProviderStreamOptions>;
pub type ModelsSimpleStreamOptions = ModelsRequestOptions<SimpleStreamOptions>;
pub type ModelsDeferredFetchOptions = ModelsRequestOptions<DeferredFetchOptions>;
pub type ModelsDeferredCancelOptions = ModelsRequestOptions<DeferredCancelOptions>;
pub type ModelsImagesOptions = ModelsRequestOptions<ImagesOptions>;
pub type ModelsClassifierOptions = ModelsRequestOptions<ClassifierOptions>;

pub(crate) trait RequestOptions<M>: Send + 'static {
  fn request(&self) -> &ProviderRequestOptions<M>;
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<M>;
}

impl RequestOptions<Model> for ProviderStreamOptions {
  fn request(&self) -> &ProviderRequestOptions<Model> {
    &self.stream.request
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<Model> {
    &mut self.stream.request
  }
}

impl RequestOptions<Model> for SimpleStreamOptions {
  fn request(&self) -> &ProviderRequestOptions<Model> {
    &self.stream.request
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<Model> {
    &mut self.stream.request
  }
}

impl RequestOptions<Model> for DeferredFetchOptions {
  fn request(&self) -> &ProviderRequestOptions<Model> {
    &self.request
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<Model> {
    &mut self.request
  }
}

impl RequestOptions<Model> for DeferredCancelOptions {
  fn request(&self) -> &ProviderRequestOptions<Model> {
    self
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<Model> {
    self
  }
}

impl RequestOptions<ImageModel> for ImagesOptions {
  fn request(&self) -> &ProviderRequestOptions<ImageModel> {
    &self.request
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<ImageModel> {
    &mut self.request
  }
}

impl RequestOptions<ClassifierModel> for ClassifierOptions {
  fn request(&self) -> &ProviderRequestOptions<ClassifierModel> {
    &self.request
  }
  fn request_mut(&mut self) -> &mut ProviderRequestOptions<ClassifierModel> {
    &mut self.request
  }
}

fn signal_aborted(signal: Option<&AbortSignal>) -> bool {
  signal.is_some_and(AbortSignal::aborted)
}

impl Models {
  fn require_provider<M: CatalogModel>(&self, model: &M) -> Result<Arc<Provider>, Thrown> {
    self.get_provider(model.provider_id()).ok_or_else(|| {
      models_error(
        ModelsErrorCode::Provider,
        format!("Unknown provider: {}", model.provider_id()),
      )
    })
  }

  pub(super) async fn apply_auth<M: CatalogModel, O: RequestOptions<M>>(
    &self,
    model: &M,
    options: ModelsRequestOptions<O>,
  ) -> Result<(M, O), Thrown> {
    self.require_provider(model)?;
    let ModelsRequestOptions {
      options: mut provider_options,
      transform_headers,
    } = options;
    let request = provider_options.request_mut();
    let Some(resolution) = self
      .get_auth_for_model(
        model,
        AuthResolutionOverrides {
          api_key: request.api_key.clone(),
          env: request.env.clone(),
          signal: request.signal.clone(),
          ..AuthResolutionOverrides::default()
        },
      )
      .await?
    else {
      return Err(::core::convert::Into::into({
        models_error(
          ModelsErrorCode::Auth,
          format!("Provider is not configured: {}", model.provider_id()),
        )
      }));
    };
    let auth = resolution.auth;

    request.account = if request.api_key.is_some() {
      RequestAccount::Explicit
    } else {
      self
        .credentials
        .account()
        .map_or(RequestAccount::Untracked, RequestAccount::Stored)
    };
    let api_key = request.api_key.take().or(auth.api_key);
    let mut headers = merge_headers(auth.headers.as_ref(), request.headers.as_ref());
    if let Some(transform) = transform_headers {
      headers = Some(transform(headers.unwrap_or_default()).await?);
    }
    let request_env = request.env.take();
    let env: Option<ProviderEnv> =
      resolution
        .env
        .into_iter()
        .chain(request_env)
        .reduce(|mut env, next| {
          env.extend(next);
          env
        });
    let mut request_model = model.clone();
    if let Some(base_url) = auth.base_url.filter(|base_url| !base_url.is_empty()) {
      request_model.set_base_url(base_url);
    }
    request.api_key = api_key;
    request.headers = headers;
    request.env = env;
    Ok((request_model, provider_options))
  }

  pub fn issue_authenticated<'a>(
    self,
    request: &'a Model,
    options: ProviderRequestOptions,
    issue: impl Fn(&Model, ProviderRequestOptions) -> AssistantMessageEventStream + 'a,
  ) -> impl Future<Output = Result<AssistantMessageEventStream, Thrown>> + 'a {
    self.issue_with_reauth(request, options.into(), issue)
  }

  async fn issue_with_reauth<O: RequestOptions<Model> + Clone>(
    mut self,
    request: &Model,
    options: ModelsRequestOptions<O>,
    issue: impl Fn(&Model, O) -> AssistantMessageEventStream,
  ) -> Result<AssistantMessageEventStream, Thrown> {
    if options.options.request().api_key.is_some() {
      let (model, options) = self.apply_auth(request, options).await?;
      return Ok(issue(&model, options));
    }
    if let Some(credentials) = self.credentials.for_request(request) {
      self.credentials = credentials;
    }
    let signal = operation_signal(options.options.request().signal.clone());
    let (request_model, request_options) = self.apply_auth(request, options.clone()).await?;
    let oauth = self
      .get_provider(request.provider.as_str())
      .and_then(|provider| provider.auth.oauth.clone());
    let used = if oauth.is_some() {
      match self
        .credentials
        .read(request.provider.as_str(), AuthOperationOptions::default())
        .await
      {
        Ok(Some(Credential::OAuth(used))) => Some(used),
        Ok(Some(Credential::ApiKey(_)) | None) | Err(_) => None,
      }
    } else {
      None
    };
    let first = issue(&request_model, request_options);
    let (Some(oauth), Some(used)) = (oauth, used) else {
      return Ok(first);
    };
    let mut events = first.events();
    let mut held = Vec::new();
    let rejected = loop {
      let Some(event) = events.next().await else {
        break false;
      };
      let decided = if let AssistantMessageEvent::Error { error, .. } = &event {
        // The provider classified the failure as unauthenticated
        // (its newest `provider_stream_failure` diagnostic).
        Some(
          error.provider == request.provider
            && error
              .diagnostics
              .as_deref()
              .unwrap_or_default()
              .iter()
              .rev()
              .find(|diagnostic| matches!(diagnostic.kind, DiagnosticKind::ProviderStreamFailure))
              .and_then(|diagnostic| diagnostic.details.as_ref()?.get("kind")?.as_str())
              == Some(StreamFailureKind::Auth.as_str()),
        )
      } else if matches!(event, AssistantMessageEvent::Start { .. }) {
        None
      } else {
        // Prompt progress: the server accepted the request.
        Some(false)
      };
      held.push(event);
      if let Some(rejected) = decided {
        break rejected;
      }
    };
    if rejected {
      let rejected_access = used.access.clone();
      let refreshed = refresh_stored_oauth_credential(
        self.credentials.as_ref(),
        request.provider.as_str(),
        &oauth,
        move |current| current.access == rejected_access,
        &signal,
      )
      .await;
      if matches!(&refreshed, Ok(Some(fresh)) if fresh.access != used.access) {
        let (request_model, request_options) = self.apply_auth(request, options).await?;
        return Ok(issue(&request_model, request_options));
      }
    }
    let relay = AssistantMessageEventStream::new();
    for event in held {
      relay.push(event);
    }
    let tail = relay.downgrade();
    tokio::spawn(async move {
      let forward = async {
        while let Some(event) = events.next().await {
          tail.push(event);
        }
        tail.end(Some(first.result().await));
      };
      tokio::select! {
        biased;
        () = tail.closed() => {},
        () = forward => {},
      }
    });
    Ok(relay)
  }

  #[must_use]
  pub fn stream(
    &self,
    model: &Model,
    context: Context,
    mut options: ModelsApiStreamOptions,
  ) -> AssistantMessageEventStream {
    let transcript = normalize_context(context);
    let this = self.clone();
    let request = model.clone();
    let stream = &mut options.options.stream;
    let cancellation = StreamCancellation::new(stream.request.signal.take());
    stream.request.signal = Some(cancellation.signal().clone());
    let watch = StreamWatch {
      idle: StreamIdle::arm(
        &mut stream.request,
        Some(&mut stream.on_provider_stream_event),
      ),
      repeat: Some(StreamRepeat::arm(&mut stream.request)),
      cancellation: Some(cancellation),
    };
    watched_lazy_stream(model, watch, async move {
      let provider = this.require_provider(&request)?;
      let issue = provider.stream.clone();
      this
        .issue_with_reauth(&request, options, move |model, options| {
          issue(model, &transcript, options)
        })
        .await
    })
  }

  pub async fn complete(
    &self,
    model: &Model,
    context: Context,
    options: ModelsApiStreamOptions,
  ) -> AssistantMessage {
    self.stream(model, context, options).into_result().await
  }

  #[must_use]
  pub fn stream_simple(
    &self,
    model: &Model,
    context: Context,
    mut options: ModelsSimpleStreamOptions,
  ) -> AssistantMessageEventStream {
    let transcript = normalize_context(context);
    let this = self.clone();
    let request = model.clone();
    let stream = &mut options.options.stream;
    let cancellation = StreamCancellation::new(stream.request.signal.take());
    stream.request.signal = Some(cancellation.signal().clone());
    let watch = StreamWatch {
      idle: StreamIdle::arm(
        &mut stream.request,
        Some(&mut stream.on_provider_stream_event),
      ),
      repeat: Some(StreamRepeat::arm(&mut stream.request)),
      cancellation: Some(cancellation),
    };
    watched_lazy_stream(model, watch, async move {
      let provider = this.require_provider(&request)?;
      let issue = provider.stream_simple.clone();
      this
        .issue_with_reauth(&request, options, move |model, options| {
          issue(model, &transcript, options)
        })
        .await
    })
  }

  pub async fn complete_simple(
    &self,
    model: &Model,
    context: Context,
    options: ModelsSimpleStreamOptions,
  ) -> AssistantMessage {
    self
      .stream_simple(model, context, options)
      .into_result()
      .await
  }

  #[must_use]
  pub fn stream_deferred(
    &self,
    model: &Model,
    handle: &DeferredHandle,
    mut options: ModelsDeferredFetchOptions,
  ) -> AssistantMessageEventStream {
    let this = self.clone();
    let request = model.clone();
    let handle = handle.clone();
    let cancellation = StreamCancellation::new(options.options.request.signal.take());
    options.options.request.signal = Some(cancellation.signal().clone());
    let watch = StreamWatch {
      idle: StreamIdle::arm(&mut options.options.request, None),
      repeat: None,
      cancellation: Some(cancellation),
    };
    watched_lazy_stream(model, watch, async move {
      let provider = this.require_provider(&request)?;
      let Some(fetch_deferred) = provider.fetch_deferred.clone() else {
        return Err(::core::convert::Into::into({
          models_error(
            ModelsErrorCode::Provider,
            format!(
              "Provider {} does not support deferred responses",
              request.provider
            ),
          )
        }));
      };
      let (request_model, request_options) = this.apply_auth(&request, options).await?;
      Ok(fetch_deferred(&request_model, &handle, request_options))
    })
  }

  pub async fn fetch_deferred(
    &self,
    model: &Model,
    handle: &DeferredHandle,
    options: ModelsDeferredFetchOptions,
  ) -> AssistantMessage {
    self
      .stream_deferred(model, handle, options)
      .into_result()
      .await
  }

  /// # Errors
  pub async fn cancel_deferred(
    &self,
    model: &Model,
    handle: &DeferredHandle,
    options: ModelsDeferredCancelOptions,
  ) -> Result<(), Thrown> {
    let provider = self.require_provider(model)?;
    let Some(cancel_deferred) = provider.cancel_deferred.clone() else {
      return Err(::core::convert::Into::into({
        models_error(
          ModelsErrorCode::Provider,
          format!(
            "Provider {} does not support deferred responses",
            model.provider
          ),
        )
      }));
    };
    let (request_model, request_options) = self.apply_auth(model, options).await?;
    cancel_deferred(&request_model, handle, request_options).await
  }

  async fn try_generate_images(
    &self,
    model: &ImageModel,
    context: &ImagesContext,
    options: ModelsImagesOptions,
  ) -> Result<AssistantImages, Thrown> {
    let provider = self.require_provider(model)?;
    let Some(generate_images) = provider.generate_images.clone() else {
      return Err(::core::convert::Into::into({
        models_error(
          ModelsErrorCode::Provider,
          format!(
            "Provider {} does not support image generation",
            model.provider
          ),
        )
      }));
    };
    let (request_model, request_options) = self.apply_auth(model, options).await?;
    Ok(generate_images(&request_model, context, request_options).await)
  }

  pub async fn generate_images(
    &self,
    model: &ImageModel,
    context: &ImagesContext,
    options: ModelsImagesOptions,
  ) -> AssistantImages {
    let signal = options.options.request.signal.clone();
    self
      .try_generate_images(model, context, options)
      .await
      .unwrap_or_else(|error| image_error_result(model, &error, signal_aborted(signal.as_ref())))
  }

  async fn try_classify(
    &self,
    model: &ClassifierModel,
    context: &ClassifierContext,
    options: ModelsClassifierOptions,
  ) -> Result<ClassifierResult, Thrown> {
    assert_classifier_input_supported(model, context).map_err(|error| Arc::new(error) as Thrown)?;
    let provider = self.require_provider(model)?;
    let Some(classify) = provider.classify.clone() else {
      return Err(::core::convert::Into::into({
        models_error(
          ModelsErrorCode::Provider,
          format!(
            "Provider {} does not support classification",
            model.provider
          ),
        )
      }));
    };
    let (request_model, request_options) = self.apply_auth(model, options).await?;
    Ok(classify(&request_model, context, request_options).await)
  }

  pub async fn classify(
    &self,
    model: &ClassifierModel,
    context: &ClassifierContext,
    options: ModelsClassifierOptions,
  ) -> ClassifierResult {
    let signal = options.options.request.signal.clone();
    self
      .try_classify(model, context, options)
      .await
      .unwrap_or_else(|error| {
        classifier_error_result(model, &error, signal_aborted(signal.as_ref()))
      })
  }
}
