use std::path::PathBuf;

use crate::hashline::HashlineParseError;
use crate::write::WriteRefusal;

#[derive(Debug, thiserror::Error)]
pub enum EditError {
  #[error("{message}")]
  Parse { message: String },
  #[error(transparent)]
  Syntax(#[from] HashlineParseError),
  #[error("{0}")]
  Apply(String),
  #[error("{0}")]
  Match(String),
  #[error("Did not write {display}: {reason}")]
  Refused {
    display: String,
    #[source]
    reason: WriteRefusal,
  },
  #[error("{display}: {source}")]
  Io {
    display: String,
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
}

impl EditError {
  pub fn parse(message: impl Into<String>) -> Self {
    Self::Parse {
      message: message.into(),
    }
  }

  pub fn apply(message: impl Into<String>) -> Self {
    Self::Apply(message.into())
  }

  pub fn matched(message: impl Into<String>) -> Self {
    Self::Match(message.into())
  }
}

pub type EditResult<T> = Result<T, EditError>;
