use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::color::{Mode, Rgb};
use crate::rules::{RawTheme, RawValue, ThemeLoadError, ThemeRules};
use crate::token::Token;

pub const DEFAULT_THEME_NAME: &str = "forge";

pub const LIGHT_THEME_NAME: &str = "light";

const BUILTINS: [(&str, &str); 3] = [
  (DEFAULT_THEME_NAME, include_str!("../themes/forge.json")),
  ("dark", include_str!("../themes/dark.json")),
  (LIGHT_THEME_NAME, include_str!("../themes/light.json")),
];

pub const BUILTIN_THEME_NAMES: [&str; 3] = [BUILTINS[0].0, BUILTINS[1].0, BUILTINS[2].0];

pub(crate) fn read_theme(path: &Path) -> Result<RawTheme, ThemeFileError> {
  let raw = std::fs::read_to_string(path).map_err(|source| ThemeFileError::Read {
    path: path.to_path_buf(),
    source,
  })?;
  RawTheme::decode(&raw).map_err(|source| ThemeFileError::Parse {
    path: path.to_path_buf(),
    source,
  })
}

fn builtin_json(name: &str) -> Option<&'static str> {
  BUILTINS
    .iter()
    .find(|(bundled, _)| *bundled == name)
    .map(|(_, json)| *json)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorValue {
  Default,
  Indexed(u8),
  Rgb(Rgb),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportSurface {
  Page,
  Card,
  Info,
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct ThemeDecodeError(#[from] serde_json::Error);

#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
  #[error(transparent)]
  Parse(#[from] ThemeDecodeError),
  #[error("Invalid theme {name}: {source}")]
  Invalid {
    name: String,
    #[source]
    source: ThemeLoadError,
  },
}

#[derive(Debug, thiserror::Error)]
pub enum ThemeFileError {
  #[error("Failed to read theme {}: {source}", path.display())]
  Read {
    path: PathBuf,
    #[source]
    source: std::io::Error,
  },
  #[error("Failed to parse theme {}: {source}", path.display())]
  Parse {
    path: PathBuf,
    #[source]
    source: ThemeDecodeError,
  },
  #[error("Invalid theme {}: {source}", path.display())]
  Invalid {
    path: PathBuf,
    name: String,
    #[source]
    source: ThemeLoadError,
  },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
  #[serde(rename = "$schema")]
  _schema: Option<String>,
  name: String,
  #[serde(default)]
  vars: BTreeMap<String, Value>,
  colors: BTreeMap<String, Value>,
  #[serde(default)]
  export: ExportSection,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ExportSection {
  #[serde(rename = "pageBg")]
  page: Option<Value>,
  #[serde(rename = "cardBg")]
  card: Option<Value>,
  #[serde(rename = "infoBg")]
  info: Option<Value>,
}

impl RawTheme {
  /// # Errors
  pub fn decode(raw: &str) -> Result<RawTheme, ThemeDecodeError> {
    let file: ThemeFile = serde_json::from_str(raw)?;
    let (names, values): (Vec<String>, Vec<Value>) = file.vars.into_iter().unzip();
    let raw_value = |value: Value| match value {
      Value::String(text) => {
        let var = names.binary_search(&text).ok();
        RawValue::Str { text, var }
      }
      Value::Number(number) => RawValue::Num(number.to_string()),
      Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => {
        RawValue::Other(value.to_string())
      }
    };
    let var_values: Vec<RawValue> = values.into_iter().map(&raw_value).collect();
    let colors = file
      .colors
      .into_iter()
      .map(|(key, value)| {
        let token = Token::from_name(&key);
        (key, token, raw_value(value))
      })
      .collect();
    let export =
      [file.export.page, file.export.card, file.export.info].map(|value| value.map(raw_value));
    Ok(RawTheme {
      vars: names.into_iter().zip(var_values).collect(),
      colors,
      export,
      name: file.name,
    })
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
  name: String,
  colors: [ColorValue; Token::ALL.len()],
  paints: [Rgb; Token::ALL.len()],
  declared_background: Option<Rgb>,
  export: [Option<Rgb>; 3],
  mode: Mode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteParts {
  pub name: String,
  pub colors: [ColorValue; Token::ALL.len()],
  pub paints: [Rgb; Token::ALL.len()],
  pub declared_background: Option<Rgb>,
  pub export: [Option<Rgb>; 3],
  pub mode: Mode,
}

impl Palette {
  #[must_use]
  pub fn new(parts: PaletteParts) -> Palette {
    let PaletteParts {
      name,
      colors,
      paints,
      declared_background,
      export,
      mode,
    } = parts;
    Palette {
      name,
      colors,
      paints,
      declared_background,
      export,
      mode,
    }
  }

  /// # Errors
  pub fn parse(raw: &str, rules: ThemeRules) -> Result<Palette, ThemeError> {
    let theme = RawTheme::decode(raw)?;
    (rules.load)(&theme).map_err(|source| ThemeError::Invalid {
      name: theme.name,
      source,
    })
  }

  /// # Errors
  pub fn load(path: &Path, rules: ThemeRules) -> Result<Palette, ThemeFileError> {
    let theme = read_theme(path)?;
    (rules.load)(&theme).map_err(|source| ThemeFileError::Invalid {
      path: path.to_path_buf(),
      name: theme.name,
      source,
    })
  }

  /// # Panics
  #[must_use]
  pub fn builtin(name: &str, rules: ThemeRules) -> Option<Palette> {
    let raw = builtin_json(name)?;
    Some(
      Palette::parse(raw, rules)
        .unwrap_or_else(|error| panic!("builtin theme {name} is valid: {error:?}")),
    )
  }

  /// # Panics
  #[must_use]
  pub fn default_theme(rules: ThemeRules) -> Palette {
    Palette::builtin(DEFAULT_THEME_NAME, rules).expect("the default theme is a builtin")
  }

  #[must_use]
  pub fn name(&self) -> &str {
    &self.name
  }

  #[must_use]
  pub fn value(&self, token: Token) -> ColorValue {
    self.colors[token as usize]
  }

  #[must_use]
  pub fn rgb(&self, token: Token) -> Rgb {
    self.paints[token as usize]
  }

  #[must_use]
  pub fn mode(&self) -> Mode {
    self.mode
  }

  #[must_use]
  pub fn declared_background(&self) -> Option<Rgb> {
    self.declared_background
  }

  #[must_use]
  pub fn export_surface(&self, surface: ExportSurface) -> Option<Rgb> {
    self.export[surface as usize]
  }
}

#[cfg(test)]
mod tests {
  use crate::{RawTheme, RawValue, Token};

  #[test]
  fn decode_indexes_vars_by_sorted_key_order() {
    let theme = RawTheme::decode(
      r#"{"name":"test","vars":{"z":"red","a":"blue"},"colors":{"accent":"z","border":"missing"}}"#,
    )
    .expect("valid theme JSON");

    assert_eq!(
      theme,
      RawTheme {
        name: "test".into(),
        vars: vec![
          (
            "a".into(),
            RawValue::Str {
              text: "blue".into(),
              var: None,
            },
          ),
          (
            "z".into(),
            RawValue::Str {
              text: "red".into(),
              var: None,
            },
          ),
        ],
        colors: vec![
          (
            "accent".into(),
            Some(Token::Accent),
            RawValue::Str {
              text: "z".into(),
              var: Some(1),
            },
          ),
          (
            "border".into(),
            Some(Token::Border),
            RawValue::Str {
              text: "missing".into(),
              var: None,
            },
          ),
        ],
        export: [None, None, None],
      }
    );
  }
}
