//! A theme file decoded ([`RawTheme`]) and the complete [`Palette`] the
//! theme rules ([`ThemeRules`]) give it: every token defined, the color
//! each token paints, light or dark.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::color::{Mode, Rgb};
use crate::rules::{RawTheme, RawValue, ThemeLoadError, ThemeRules};
use crate::token::Token;

/// The theme an empty name and every failed lookup resolve to.
pub const DEFAULT_THEME_NAME: &str = "forge";

/// The builtin theme of the light mode.
pub const LIGHT_THEME_NAME: &str = "light";

/// The bundled themes in lookup order (the rules' builtins 0, 1, 2): each
/// name and the file it loads.
const BUILTINS: [(&str, &str); 3] = [
    (DEFAULT_THEME_NAME, include_str!("../themes/forge.json")),
    ("dark", include_str!("../themes/dark.json")),
    (LIGHT_THEME_NAME, include_str!("../themes/light.json")),
];

/// The bundled theme names, in lookup order (the rules' builtins 0, 1, 2).
pub const BUILTIN_THEME_NAMES: [&str; 3] = [BUILTINS[0].0, BUILTINS[1].0, BUILTINS[2].0];

/// The theme object of the file at `path`, or why it is none.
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

/// The bundled theme file of `name`.
fn builtin_json(name: &str) -> Option<&'static str> {
    BUILTINS
        .iter()
        .find(|(bundled, _)| *bundled == name)
        .map(|(_, json)| *json)
}

/// A token's color after variable resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorValue {
    /// `""`: the terminal's default color for the token's layer.
    Default,
    /// `0`-`255`: an xterm-256 palette index.
    Indexed(u8),
    /// `#rrggbb`.
    Rgb(Rgb),
}

/// The HTML export's three backgrounds a theme may set in its `export`
/// section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportSurface {
    Page,
    Card,
    Info,
}

/// Why theme text is not a theme object: bad JSON, a wrong shape or an
/// unknown key (the decoder's message).
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct ThemeDecodeError(#[from] serde_json::Error);

/// Why theme text did not become a palette.
#[derive(Debug, thiserror::Error)]
pub enum ThemeError {
    /// Not a theme object.
    #[error(transparent)]
    Parse(#[from] ThemeDecodeError),
    /// A theme object named `name` whose colors are not valid.
    #[error("Invalid theme {name}: {source}")]
    Invalid {
        name: String,
        #[source]
        source: ThemeLoadError,
    },
}

/// Why the theme file at `path` did not load; the text names the file.
#[derive(Debug, thiserror::Error)]
pub enum ThemeFileError {
    /// The file could not be read.
    #[error("Failed to read theme {}: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The file is not a theme object.
    #[error("Failed to parse theme {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: ThemeDecodeError,
    },
    /// A theme object advertising `name` whose colors are not valid.
    #[error("Invalid theme {}: {source}", path.display())]
    Invalid {
        path: PathBuf,
        name: String,
        #[source]
        source: ThemeLoadError,
    },
}

/// A theme file (the `theme-schema.json` shape); `$schema` rides along.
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
    /// Decode theme file text: its keys in order, each string with the
    /// index of the variable it names, other values as JSON writes them.
    ///
    /// # Errors
    ///
    /// [`ThemeDecodeError`] when the text is not a theme object (bad JSON,
    /// a wrong shape, an unknown top-level or export key).
    pub fn decode(raw: &str) -> Result<RawTheme, ThemeDecodeError> {
        let file: ThemeFile = serde_json::from_str(raw)?;
        // The var names in key order (sorted, unique): a string's var is its
        // index there.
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
        let export = [file.export.page, file.export.card, file.export.info]
            .map(|value| value.map(raw_value));
        Ok(RawTheme {
            vars: names.into_iter().zip(var_values).collect(),
            colors,
            export,
            name: file.name,
        })
    }
}

/// A complete theme: a value for every token and the color it paints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    name: String,
    colors: [ColorValue; Token::ALL.len()],
    paints: [Rgb; Token::ALL.len()],
    /// The file's own `background`, when it is `#rrggbb`.
    declared_background: Option<Rgb>,
    export: [Option<Rgb>; 3],
    mode: Mode,
}

/// The parts of a [`Palette`], as the theme rules complete them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteParts {
    pub name: String,
    /// The value of each token, in [`Token::ALL`] order.
    pub colors: [ColorValue; Token::ALL.len()],
    /// The color each token paints where the terminal cannot be asked.
    pub paints: [Rgb; Token::ALL.len()],
    /// The file's own `background`, when it is `#rrggbb`.
    pub declared_background: Option<Rgb>,
    /// The export page, card and info backgrounds the file sets.
    pub export: [Option<Rgb>; 3],
    pub mode: Mode,
}

impl Palette {
    /// The palette the theme rules completed.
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

    /// Decode and complete theme file text.
    ///
    /// # Errors
    ///
    /// [`ThemeError::Parse`] when the text is not a theme object;
    /// [`ThemeError::Invalid`] when the rules find its colors invalid.
    pub fn parse(raw: &str, rules: ThemeRules) -> Result<Palette, ThemeError> {
        let theme = RawTheme::decode(raw)?;
        (rules.load)(&theme).map_err(|source| ThemeError::Invalid {
            name: theme.name,
            source,
        })
    }

    /// Read, decode and complete the theme file at `path`.
    ///
    /// # Errors
    ///
    /// A [`ThemeFileError`] naming the path and, when the file is a theme
    /// object, the name it advertises.
    pub fn load(path: &Path, rules: ThemeRules) -> Result<Palette, ThemeFileError> {
        let theme = read_theme(path)?;
        (rules.load)(&theme).map_err(|source| ThemeFileError::Invalid {
            path: path.to_path_buf(),
            name: theme.name,
            source,
        })
    }

    /// The builtin theme `name` ([`BUILTIN_THEME_NAMES`]).
    ///
    /// # Panics
    ///
    /// Panics when a bundled file is invalid: the bundled files are
    /// build-time data, and a test loads each one.
    #[must_use]
    pub fn builtin(name: &str, rules: ThemeRules) -> Option<Palette> {
        let raw = builtin_json(name)?;
        Some(
            Palette::parse(raw, rules)
                .unwrap_or_else(|error| panic!("builtin theme {name} is valid: {error:?}")),
        )
    }

    /// The default theme ([`DEFAULT_THEME_NAME`]).
    ///
    /// # Panics
    ///
    /// Never: the default theme is a builtin, and the builtins are valid.
    #[must_use]
    pub fn default_theme(rules: ThemeRules) -> Palette {
        Palette::builtin(DEFAULT_THEME_NAME, rules).expect("the default theme is a builtin")
    }

    /// The name the theme advertises.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The token's value as the file set it (or as it fell back).
    #[must_use]
    pub fn value(&self, token: Token) -> ColorValue {
        self.colors[token as usize]
    }

    /// The color the token paints where the terminal cannot be asked.
    #[must_use]
    pub fn rgb(&self, token: Token) -> Rgb {
        self.paints[token as usize]
    }

    /// The theme's mode, from its background's luminance.
    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The file's own `background` key, when it is `#rrggbb` (the
    /// terminal UI's onboarding canvas); `None` when the background fell
    /// back.
    #[must_use]
    pub fn declared_background(&self) -> Option<Rgb> {
        self.declared_background
    }

    /// The export background the file sets for `surface`, if any.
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
