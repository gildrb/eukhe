use serde::Serializer;

const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FiniteForm {
  Integer(i64),
  Float(f64),
}

#[must_use]
pub fn finite_form(value: f64) -> FiniteForm {
  if value.fract() == 0.0 && value.abs() < MAX_EXACT_INTEGER {
    // The guard proves the conversion exact: whole value, |v| < 2^53.
    #[allow(clippy::cast_possible_truncation)]
    return FiniteForm::Integer(value as i64);
  }
  FiniteForm::Float(value)
}

/// # Errors
// serde's `serialize_with` contract passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
  let value = *value;
  if !value.is_finite() {
    return serializer.serialize_none();
  }
  match finite_form(value) {
    FiniteForm::Integer(whole) => serializer.serialize_i64(whole),
    FiniteForm::Float(value) => serializer.serialize_f64(value),
  }
}

pub mod option {
  use serde::Serializer;

  /// # Errors
  // serde's `serialize_with` contract passes the field by reference.
  #[allow(clippy::ref_option)]
  pub fn serialize<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    if let Some(number) = value {
      super::serialize(number, serializer)
    } else {
      serializer.serialize_none()
    }
  }
}
