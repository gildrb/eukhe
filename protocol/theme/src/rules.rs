use crate::palette::Palette;
use crate::token::Token;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawValue {
  Str { text: String, var: Option<usize> },
  Num(String),
  Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTheme {
  pub name: String,
  pub vars: Vec<(String, RawValue)>,
  pub colors: Vec<(String, Option<Token>, RawValue)>,
  pub export: [Option<RawValue>; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawSource<'a> {
  pub custom: bool,
  pub stem: Option<&'a str>,
  pub theme: Option<&'a RawTheme>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
  Builtin(usize),
  File(usize, Box<Palette>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
  Failed(usize),
  NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
  Loaded,
  Invalid(ThemeLoadError),
  NoTheme,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct ThemeLoadError {
  pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
  pub theme: Choice,
  pub cause: Option<Cause>,
  pub clashes: Vec<(usize, usize)>,
  pub broken: Vec<usize>,
  pub outcomes: Vec<Outcome>,
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeRules {
  pub load: fn(&RawTheme) -> Result<Palette, ThemeLoadError>,
  pub resolve: fn(&str, &[RawSource<'_>]) -> Picked,
}
