use eukhe_types::path_policy::RealPath;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
  Read,
  List,
  Search,
  Write,
}

pub trait AccessGate: Sync {
  /// # Errors
  fn check(&self, access: Access, real: &RealPath, display: &str) -> Result<(), AccessRefusal>;
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct AccessRefusal(Box<dyn std::error::Error + Send + Sync>);

impl AccessRefusal {
  pub fn new(reason: impl std::error::Error + Send + Sync + 'static) -> Self {
    Self(Box::new(reason))
  }
}

#[cfg(test)]
pub(crate) struct Open;

#[cfg(test)]
impl AccessGate for Open {
  fn check(&self, _access: Access, _real: &RealPath, _display: &str) -> Result<(), AccessRefusal> {
    Ok(())
  }
}
