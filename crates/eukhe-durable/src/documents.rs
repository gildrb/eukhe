use std::error::Error;
use std::fmt;
use std::sync::Arc;

use eukhe_chord::delta::Op;
use eukhe_chord::json::{from_json, to_json, JsonError, JsonObject, JsonValue};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::types::{
  CheckpointInfo, ConversationId, ConversationSemantics, DocumentAddress, DocumentCreate,
  DocumentId, DocumentIdentity, DocumentRecordScope, DocumentScope, DocumentSemantics, LatestFork,
  RewindableFork, StoredDocument, TaskId,
};

pub type CallbackError = Box<dyn Error + Send + Sync + 'static>;

const MAX_VERSION: u64 = (1 << 53) - 1;

pub type MigrateFn<T> = fn(&JsonObject, u64) -> Result<T, CallbackError>;

pub type CheckpointWhenFn = fn(&JsonObject, &[Op], CheckpointInfo) -> bool;

pub struct DocDefinition<T> {
  pub kind: &'static str,
  pub version: u64,
  pub initial: fn() -> T,
  pub migrate: Option<MigrateFn<T>>,
  pub checkpoint_when: Option<CheckpointWhenFn>,
}

pub struct DocFamilyDefinition<T, I> {
  pub kind: &'static str,
  pub version: u64,
  pub initial: fn(I) -> T,
  pub migrate: Option<MigrateFn<T>>,
  pub checkpoint_when: Option<CheckpointWhenFn>,
}

impl<T> Clone for DocDefinition<T> {
  fn clone(&self) -> Self {
    *self
  }
}

impl<T> Copy for DocDefinition<T> {}

impl<T, I> Clone for DocFamilyDefinition<T, I> {
  fn clone(&self) -> Self {
    *self
  }
}

impl<T, I> Copy for DocFamilyDefinition<T, I> {}

impl<T> fmt::Debug for DocDefinition<T> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("DocDefinition")
      .field("kind", &self.kind)
      .field("version", &self.version)
      .finish_non_exhaustive()
  }
}

impl<T, I> fmt::Debug for DocFamilyDefinition<T, I> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("DocFamilyDefinition")
      .field("kind", &self.kind)
      .field("version", &self.version)
      .finish_non_exhaustive()
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Document {kind} version must be a positive integer")]
pub struct DefinitionError {
  pub kind: &'static str,
}

const fn validate_version(kind: &'static str, version: u64) -> Result<(), DefinitionError> {
  if version == 0 || version > MAX_VERSION {
    return Err(DefinitionError { kind });
  }
  Ok(())
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum DocumentError {
  #[error("Document {kind} requires a {scope} ID")]
  MissingOwner { kind: String, scope: &'static str },
  #[error("Document {id} ({kind}) does not match the supplied definition semantics")]
  SemanticsMismatch { id: DocumentId, kind: String },
  #[error("Document {id} ({kind}) has newer version {version} than {supported}")]
  NewerVersion {
    id: DocumentId,
    kind: String,
    version: u64,
    supported: u64,
  },
  #[error("Document {id} ({kind}) requires migration from version {version}")]
  MigrationRequired {
    id: DocumentId,
    kind: String,
    version: u64,
  },
  #[error(transparent)]
  Migrate(Arc<dyn Error + Send + Sync + 'static>),
  #[error("Document {kind} value is not a JSON object")]
  NotAnObject { kind: String },
  #[error(transparent)]
  Json(Arc<JsonError>),
}

impl From<JsonError> for DocumentError {
  fn from(error: JsonError) -> Self {
    Self::Json(Arc::new(error))
  }
}

pub trait AnyDocDefinition: Send + Sync + 'static {
  fn kind(&self) -> &'static str;
  fn version(&self) -> u64;
  fn semantics(&self) -> DocumentSemantics;
  fn is_family(&self) -> bool;
  fn has_migrate(&self) -> bool;
  /// # Errors
  fn initial(&self, seed: Option<&JsonValue>) -> Result<Arc<JsonObject>, DocumentError>;
  fn migrate(
    &self,
    value: &JsonObject,
    from_version: u64,
  ) -> Option<Result<Arc<JsonObject>, DocumentError>>;
  fn checkpoint_when(&self, value: &JsonObject, ops: &[Op], info: CheckpointInfo) -> bool;
}

pub trait DocToken: AnyDocDefinition + Copy {
  type Value: Serialize + DeserializeOwned;
  type Locator<'a>: Copy;
  type Seed;

  fn address(&self, locator: Self::Locator<'_>) -> DocumentAddress;

  /// # Errors
  fn encode_seed(&self, seed: &Self::Seed) -> Result<Option<JsonValue>, DocumentError>;
}

pub trait SingletonDocToken: DocToken<Seed = ()> {}

pub trait FamilyDocToken: DocToken {}

pub trait RewindableDocToken: DocToken {}

fn object_of<T: Serialize>(kind: &str, value: &T) -> Result<Arc<JsonObject>, DocumentError> {
  if let JsonValue::Object(object) = to_json(value)? {
    Ok(object)
  } else {
    Err(DocumentError::NotAnObject {
      kind: kind.to_owned(),
    })
  }
}

fn migrate_with<T: Serialize>(
  kind: &str,
  migrate: Option<MigrateFn<T>>,
  value: &JsonObject,
  from_version: u64,
) -> Option<Result<Arc<JsonObject>, DocumentError>> {
  let migrate = migrate?;
  Some(
    migrate(value, from_version)
      .map_err(|error| DocumentError::Migrate(Arc::from(error)))
      .and_then(|migrated| object_of(kind, &migrated)),
  )
}

fn address_at(kind: &'static str, scope: DocumentScope, key: Option<&str>) -> DocumentAddress {
  DocumentAddress {
    kind: kind.to_owned(),
    scope,
    key: key.map(str::to_owned),
  }
}

macro_rules! singleton_token {
    (
        $(#[$meta:meta])*
        $name:ident { $($field:ident: $field_ty:ty),* },
        semantics: |$this:ident| $semantics:expr,
        locator: <$lt:lifetime> $locator:ty => |$owner:pat_param| $scope:expr,
        define: ($($arg:ident: $arg_ty:ty),*)
    ) => {
        $(#[$meta])*
        pub struct $name<T> {
            definition: DocDefinition<T>,
            $($field: $field_ty,)*
        }

        impl<T> $name<T> {
            /// # Errors
            pub const fn define(definition: DocDefinition<T> $(, $arg: $arg_ty)*) -> Result<Self, DefinitionError> {
                match validate_version(definition.kind, definition.version) {
                    Ok(()) => Ok(Self { definition $(, $field: $arg)* }),
                    Err(error) => Err(error),
                }
            }

            #[must_use]
            pub const fn definition(&self) -> &DocDefinition<T> {
                &self.definition
            }
        }

        impl<T> Clone for $name<T> {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<T> Copy for $name<T> {}

        impl<T> fmt::Debug for $name<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).field("definition", &self.definition)$(.field(stringify!($field), &self.$field))*.finish()
            }
        }

        impl<T: Serialize + DeserializeOwned + 'static> AnyDocDefinition for $name<T> {
            fn kind(&self) -> &'static str {
                self.definition.kind
            }

            fn version(&self) -> u64 {
                self.definition.version
            }

            fn semantics(&self) -> DocumentSemantics {
                let $this = self;
                $semantics
            }

            fn is_family(&self) -> bool {
                false
            }

            fn has_migrate(&self) -> bool {
                self.definition.migrate.is_some()
            }

            fn initial(&self, _seed: Option<&JsonValue>) -> Result<Arc<JsonObject>, DocumentError> {
                object_of(self.definition.kind, &(self.definition.initial)())
            }

            fn migrate(&self, value: &JsonObject, from_version: u64) -> Option<Result<Arc<JsonObject>, DocumentError>> {
                migrate_with(self.definition.kind, self.definition.migrate, value, from_version)
            }

            fn checkpoint_when(&self, value: &JsonObject, ops: &[Op], info: CheckpointInfo) -> bool {
                self.definition.checkpoint_when.is_some_and(|when| when(value, ops, info))
            }
        }

        impl<T: Serialize + DeserializeOwned + 'static> DocToken for $name<T> {
            type Value = T;
            type Locator<$lt> = $locator;
            type Seed = ();

            fn address(&self, $owner: Self::Locator<'_>) -> DocumentAddress {
                address_at(self.definition.kind, $scope, None)
            }

            fn encode_seed(&self, _seed: &()) -> Result<Option<JsonValue>, DocumentError> {
                Ok(None)
            }
        }

        impl<T: Serialize + DeserializeOwned + 'static> SingletonDocToken for $name<T> {}
    };
}

macro_rules! family_token {
    (
        $(#[$meta:meta])*
        $name:ident { $($field:ident: $field_ty:ty),* },
        semantics: |$this:ident| $semantics:expr,
        locator: <$lt:lifetime> $locator:ty => |$owner:pat_param| ($scope:expr, $key:expr),
        define: ($($arg:ident: $arg_ty:ty),*)
    ) => {
        $(#[$meta])*
        pub struct $name<T, I> {
            definition: DocFamilyDefinition<T, I>,
            $($field: $field_ty,)*
        }

        impl<T, I> $name<T, I> {
            /// # Errors
            pub const fn define(
                definition: DocFamilyDefinition<T, I> $(, $arg: $arg_ty)*
            ) -> Result<Self, DefinitionError> {
                match validate_version(definition.kind, definition.version) {
                    Ok(()) => Ok(Self { definition $(, $field: $arg)* }),
                    Err(error) => Err(error),
                }
            }

            #[must_use]
            pub const fn definition(&self) -> &DocFamilyDefinition<T, I> {
                &self.definition
            }
        }

        impl<T, I> Clone for $name<T, I> {
            fn clone(&self) -> Self {
                *self
            }
        }

        impl<T, I> Copy for $name<T, I> {}

        impl<T, I> fmt::Debug for $name<T, I> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).field("definition", &self.definition)$(.field(stringify!($field), &self.$field))*.finish()
            }
        }

        impl<T, I> AnyDocDefinition for $name<T, I>
        where
            T: Serialize + DeserializeOwned + 'static,
            I: Serialize + DeserializeOwned + 'static,
        {
            fn kind(&self) -> &'static str {
                self.definition.kind
            }

            fn version(&self) -> u64 {
                self.definition.version
            }

            fn semantics(&self) -> DocumentSemantics {
                let $this = self;
                $semantics
            }

            fn is_family(&self) -> bool {
                true
            }

            fn has_migrate(&self) -> bool {
                self.definition.migrate.is_some()
            }

            fn initial(&self, seed: Option<&JsonValue>) -> Result<Arc<JsonObject>, DocumentError> {
                let seed: I = from_json(seed.unwrap_or(&JsonValue::Null))?;
                object_of(self.definition.kind, &(self.definition.initial)(seed))
            }

            fn migrate(&self, value: &JsonObject, from_version: u64) -> Option<Result<Arc<JsonObject>, DocumentError>> {
                migrate_with(self.definition.kind, self.definition.migrate, value, from_version)
            }

            fn checkpoint_when(&self, value: &JsonObject, ops: &[Op], info: CheckpointInfo) -> bool {
                self.definition.checkpoint_when.is_some_and(|when| when(value, ops, info))
            }
        }

        impl<T, I> DocToken for $name<T, I>
        where
            T: Serialize + DeserializeOwned + 'static,
            I: Serialize + DeserializeOwned + 'static,
        {
            type Value = T;
            type Locator<$lt> = $locator;
            type Seed = I;

            fn address(&self, $owner: Self::Locator<'_>) -> DocumentAddress {
                address_at(self.definition.kind, $scope, Some($key))
            }

            fn encode_seed(&self, seed: &I) -> Result<Option<JsonValue>, DocumentError> {
                Ok(Some(to_json(seed)?))
            }
        }

        impl<T, I> FamilyDocToken for $name<T, I>
        where
            T: Serialize + DeserializeOwned + 'static,
            I: Serialize + DeserializeOwned + 'static,
        {
        }
    };
}

singleton_token!(
    SessionDoc {},
    semantics: |_token| DocumentSemantics::Session,
    locator: <'a> () => |()| DocumentScope::Session,
    define: ()
);

singleton_token!(
    ConversationDoc { fork: LatestFork },
    semantics: |token| DocumentSemantics::Conversation(ConversationSemantics::Latest(token.fork)),
    locator: <'a> ConversationId => |conversation_id| DocumentScope::Conversation { conversation_id },
    define: (fork: LatestFork)
);

singleton_token!(
    RewindableConversationDoc { fork: RewindableFork },
    semantics: |token| DocumentSemantics::Conversation(ConversationSemantics::Rewindable(token.fork)),
    locator: <'a> ConversationId => |conversation_id| DocumentScope::Conversation { conversation_id },
    define: (fork: RewindableFork)
);

singleton_token!(
    TaskDoc {},
    semantics: |_token| DocumentSemantics::Task,
    locator: <'a> TaskId => |task_id| DocumentScope::Task { task_id },
    define: ()
);

family_token!(
    SessionDocFamily {},
    semantics: |_token| DocumentSemantics::Session,
    locator: <'a> &'a str => |key| (DocumentScope::Session, key),
    define: ()
);

family_token!(
    ConversationDocFamily { fork: LatestFork },
    semantics: |token| DocumentSemantics::Conversation(ConversationSemantics::Latest(token.fork)),
    locator: <'a> (ConversationId, &'a str) => |(conversation_id, key)| (DocumentScope::Conversation { conversation_id }, key),
    define: (fork: LatestFork)
);

family_token!(
    RewindableConversationDocFamily { fork: RewindableFork },
    semantics: |token| DocumentSemantics::Conversation(ConversationSemantics::Rewindable(token.fork)),
    locator: <'a> (ConversationId, &'a str) => |(conversation_id, key)| (DocumentScope::Conversation { conversation_id }, key),
    define: (fork: RewindableFork)
);

family_token!(
    TaskDocFamily {},
    semantics: |_token| DocumentSemantics::Task,
    locator: <'a> (TaskId, &'a str) => |(task_id, key)| (DocumentScope::Task { task_id }, key),
    define: ()
);

impl<T: Serialize + DeserializeOwned + 'static> RewindableDocToken
  for RewindableConversationDoc<T>
{
}

impl<T, I> RewindableDocToken for RewindableConversationDocFamily<T, I>
where
  T: Serialize + DeserializeOwned + 'static,
  I: Serialize + DeserializeOwned + 'static,
{
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResolvedAddress {
  pub address: DocumentAddress,
  pub id: String,
}

#[must_use]
pub fn resolve_token_address<D: DocToken>(token: &D, locator: D::Locator<'_>) -> ResolvedAddress {
  let address = token.address(locator);
  let id = address_id(&address);
  ResolvedAddress { address, id }
}

/// # Errors
pub fn resolve_address<D: AnyDocDefinition + ?Sized>(
  definition: &D,
  owner: Option<u64>,
  key: Option<&str>,
) -> Result<ResolvedAddress, DocumentError> {
  let owner_id = |scope: &'static str| {
    owner
      .filter(|&id| id <= MAX_VERSION)
      .ok_or_else(|| DocumentError::MissingOwner {
        kind: definition.kind().to_owned(),
        scope,
      })
  };
  let scope = match definition.semantics() {
    DocumentSemantics::Session => DocumentScope::Session,
    DocumentSemantics::Conversation(_) => DocumentScope::Conversation {
      conversation_id: ConversationId::from_number(owner_id("conversation")?),
    },
    DocumentSemantics::Task => DocumentScope::Task {
      task_id: TaskId::from_number(owner_id("task")?),
    },
  };
  let key = if definition.is_family() { key } else { None };
  let address = address_at(definition.kind(), scope, key);
  let id = address_id(&address);
  Ok(ResolvedAddress { address, id })
}

#[must_use]
pub fn address_id(address: &DocumentAddress) -> String {
  let owner = match address.scope {
    DocumentScope::Session => "null".to_owned(),
    DocumentScope::Conversation { conversation_id } => conversation_id.to_string(),
    DocumentScope::Task { task_id } => task_id.to_string(),
  };
  let key = address
    .key
    .as_deref()
    .map_or_else(|| "null".to_owned(), |key| JsonValue::from(key).to_string());
  format!(
    "[{},{},{owner},{key}]",
    JsonValue::from(address.kind.as_str()),
    JsonValue::from(address.scope.name()),
  )
}

/// # Errors
pub fn document_create<D: AnyDocDefinition + ?Sized>(
  definition: &D,
  address: &DocumentAddress,
  id: DocumentId,
) -> Result<DocumentCreate, DocumentError> {
  let scope = match (address.scope, definition.semantics()) {
    (DocumentScope::Session, _) => DocumentRecordScope::Session,
    (DocumentScope::Task { task_id }, _) => DocumentRecordScope::Task { task_id },
    (
      DocumentScope::Conversation { conversation_id },
      DocumentSemantics::Conversation(semantics),
    ) => DocumentRecordScope::Conversation {
      conversation_id,
      semantics,
    },
    (DocumentScope::Conversation { .. }, DocumentSemantics::Session | DocumentSemantics::Task) => {
      return Err(DocumentError::SemanticsMismatch {
        id,
        kind: address.kind.clone(),
      });
    }
  };
  Ok(DocumentCreate {
    id,
    kind: address.kind.clone(),
    key: address.key.clone(),
    scope,
  })
}

/// # Errors
pub fn check_record_scope<D: AnyDocDefinition + ?Sized>(
  definition: &D,
  record: &(impl DocumentIdentity + ?Sized),
) -> Result<(), DocumentError> {
  if record.record_scope().semantics() != definition.semantics() {
    return Err(DocumentError::SemanticsMismatch {
      id: record.id(),
      kind: record.kind().to_owned(),
    });
  }
  Ok(())
}

/// # Errors
pub fn check_record_version<D: AnyDocDefinition + ?Sized>(
  definition: &D,
  record: &(impl DocumentIdentity + ?Sized),
  version: u64,
) -> Result<(), DocumentError> {
  if version > definition.version() {
    return Err(DocumentError::NewerVersion {
      id: record.id(),
      kind: record.kind().to_owned(),
      version,
      supported: definition.version(),
    });
  }
  if version < definition.version() && !definition.has_migrate() {
    return Err(DocumentError::MigrationRequired {
      id: record.id(),
      kind: record.kind().to_owned(),
      version,
    });
  }
  Ok(())
}

/// # Errors
pub fn materialize_document<D: AnyDocDefinition + ?Sized>(
  definition: &D,
  stored: &StoredDocument,
) -> Result<Arc<JsonObject>, DocumentError> {
  materialize_document_value(definition, &stored.record, stored.version, &stored.value)
}

/// # Errors
pub fn materialize_document_value<D: AnyDocDefinition + ?Sized>(
  definition: &D,
  record: &(impl DocumentIdentity + ?Sized),
  version: u64,
  value: &Arc<JsonObject>,
) -> Result<Arc<JsonObject>, DocumentError> {
  check_record_scope(definition, record)?;
  check_record_version(definition, record, version)?;
  if version == definition.version() {
    return Ok(Arc::clone(value));
  }
  definition.migrate(value, version).unwrap_or_else(|| {
    Err(DocumentError::MigrationRequired {
      id: record.id(),
      kind: record.kind().to_owned(),
      version,
    })
  })
}

#[cfg(test)]
mod tests;
