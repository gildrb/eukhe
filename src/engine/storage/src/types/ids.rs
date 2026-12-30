use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use eukhe_chord::json::JsonValue;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub trait DurableId:
  Copy + Eq + Ord + Hash + fmt::Debug + fmt::Display + Send + Sync + 'static
{
  const KIND: &'static str;

  fn from_number(value: u64) -> Self;

  fn get(self) -> u64;
}

macro_rules! durable_id {
    ($(#[$meta:meta])* $name:ident, $kind:literal) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(u64);

        impl $name {
            #[must_use]
            pub const fn from_number(value: u64) -> Self {
                Self(value)
            }

            #[must_use]
            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl DurableId for $name {
            const KIND: &'static str = $kind;

            fn from_number(value: u64) -> Self {
                Self(value)
            }

            fn get(self) -> u64 {
                self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

durable_id!(ConversationId, "conversation");
durable_id!(EntryId, "entry");
durable_id!(SubmissionId, "submission");
durable_id!(DocumentId, "document");

pub struct TaskId<R = JsonValue> {
  value: u64,
  result: PhantomData<fn() -> R>,
}

impl<R> TaskId<R> {
  #[must_use]
  pub const fn from_number(value: u64) -> Self {
    Self {
      value,
      result: PhantomData,
    }
  }

  #[must_use]
  pub const fn get(self) -> u64 {
    self.value
  }

  #[must_use]
  pub const fn erase(self) -> TaskId {
    TaskId::from_number(self.value)
  }
}

impl<R> Clone for TaskId<R> {
  fn clone(&self) -> Self {
    *self
  }
}

impl<R> Copy for TaskId<R> {}

impl<R> PartialEq for TaskId<R> {
  fn eq(&self, other: &Self) -> bool {
    self.value == other.value
  }
}

impl<R> Eq for TaskId<R> {}

impl<R> PartialOrd for TaskId<R> {
  fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
    Some(self.cmp(other))
  }
}

impl<R> Ord for TaskId<R> {
  fn cmp(&self, other: &Self) -> std::cmp::Ordering {
    self.value.cmp(&other.value)
  }
}

impl<R> Hash for TaskId<R> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.value.hash(state);
  }
}

impl<R> fmt::Debug for TaskId<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "TaskId({})", self.value)
  }
}

impl<R> fmt::Display for TaskId<R> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(&self.value, f)
  }
}

impl<R> Serialize for TaskId<R> {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u64(self.value)
  }
}

impl<'de, R> Deserialize<'de> for TaskId<R> {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    u64::deserialize(deserializer).map(Self::from_number)
  }
}

impl<R: 'static> DurableId for TaskId<R> {
  const KIND: &'static str = "task";

  fn from_number(value: u64) -> Self {
    Self::from_number(value)
  }

  fn get(self) -> u64 {
    self.value
  }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Seq(u64);

impl Seq {
  #[must_use]
  pub const fn from_number(value: u64) -> Self {
    Self(value)
  }

  #[must_use]
  pub const fn get(self) -> u64 {
    self.0
  }
}

impl fmt::Debug for Seq {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "Seq({})", self.0)
  }
}

impl fmt::Display for Seq {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(&self.0, f)
  }
}

pub const ROOT_CONVERSATION_ID: ConversationId = ConversationId::from_number(1);
