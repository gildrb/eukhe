use std::sync::Arc;

use eukhe_chord::context::Context;
use futures::future::BoxFuture;

use crate::documents::ResolvedAddress;
use crate::documents::{resolve_token_address, AnyDocDefinition, DocToken, RewindableDocToken};
use crate::session::{erase, DocumentWatch, Session, SessionResult};
use crate::types::{EntryId, JsonObject};

pub trait DocumentReader: Send + Sync {
  fn snapshot_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>>;

  fn snapshot_as_of_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    at: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>>;
}

pub trait DocumentReaderExt: DocumentReader {
  fn snapshot<D: DocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    let resolved = resolve_token_address(token, locator);
    self.snapshot_definition(erase(token), resolved, cx)
  }

  fn snapshot_as_of<D: RewindableDocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    at: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    let resolved = resolve_token_address(token, locator);
    self.snapshot_as_of_definition(erase(token), resolved, at, cx)
  }
}

impl<T: DocumentReader + ?Sized> DocumentReaderExt for T {}

pub trait DocumentObserver: Send + Sync {
  fn watch_doc_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentWatch>>>;
}

pub trait DocumentObserverExt: DocumentObserver {
  fn watch_doc<D: DocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentWatch>>> {
    let resolved = resolve_token_address(token, locator);
    self.watch_doc_definition(erase(token), resolved, cx)
  }
}

impl<T: DocumentObserver + ?Sized> DocumentObserverExt for T {}

pub(crate) trait DocumentSource: Send + Sync {
  type Source: DocumentReader + ?Sized;
  fn documents(&self) -> &Self::Source;
}

impl<T: DocumentSource> DocumentReader for T {
  fn snapshot_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    self
      .documents()
      .snapshot_definition(definition, resolved, cx)
  }

  fn snapshot_as_of_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    at: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    self
      .documents()
      .snapshot_as_of_definition(definition, resolved, at, cx)
  }
}

impl<T: DocumentSource> DocumentObserver for T
where
  T::Source: DocumentObserver,
{
  fn watch_doc_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentWatch>>> {
    self
      .documents()
      .watch_doc_definition(definition, resolved, cx)
  }
}

impl DocumentReader for Session {
  fn snapshot_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    self.snapshot_at(&definition, resolved, cx)
  }

  fn snapshot_as_of_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    at: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    self.snapshot_as_of_at(&definition, resolved, at, cx)
  }
}

impl DocumentObserver for Session {
  fn watch_doc_definition(
    &self,
    definition: Arc<dyn AnyDocDefinition>,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentWatch>>> {
    self.watch_doc_at(&definition, resolved, cx)
  }
}
