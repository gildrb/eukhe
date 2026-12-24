use crate::rules::color::get_rgb;
use crate::wire::{Reader, WireError, Writer};
use crate::{expect_core, Entry};

mod theme_rules;
pub use theme_rules::THEME_RULES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Json<'a> {
  Str { text: &'a str, var: Option<usize> },
  Num(&'a str),
  Other(&'a str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeFile<'a> {
  pub name: &'a str,
  pub vars: Vec<(&'a str, Json<'a>)>,
  pub colors: Vec<(&'a str, Option<u32>, Json<'a>)>,
  pub export: [Option<Json<'a>>; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source<'a> {
  pub custom: bool,
  pub stem: Option<&'a str>,
  pub file: Option<ThemeFile<'a>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Value {
  #[default]
  Default,
  Indexed(u8),
  Rgb([u8; 3]),
}

pub const TOKENS: usize = 59;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Painted {
  pub values: [Value; TOKENS],
  pub paints: [[u8; 3]; TOKENS],
  pub light: bool,
  pub declared: Option<[u8; 3]>,
  pub export: [Option<[u8; 3]>; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
  Circular(String),
  NotFound(String),
  BadHex(String),
  BadValue(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
  Unknown(String),
  InColor(String, Why),
  Missing(Vec<u32>),
  InExport(usize, Why),
}

impl Fault {
  #[must_use]
  pub fn reason(&self, token: impl Fn(u32) -> String) -> String {
    match self {
      Fault::Unknown(key) => format!("unknown color token: {key}"),
      Fault::InColor(key, why) => format!("color \"{key}\": {}", why.reason()),
      Fault::Missing(tokens) => format!(
        "missing required color tokens: {}",
        tokens
          .iter()
          .map(|t| token(*t))
          .collect::<Vec<_>>()
          .join(", ")
      ),
      Fault::InExport(at, why) => {
        let key = ["pageBg", "cardBg", "infoBg"].get(*at).unwrap_or(&"?");
        format!("export \"{key}\": {}", why.reason())
      }
    }
  }
}

impl Why {
  fn reason(&self) -> String {
    match self {
      Why::Circular(name) => format!("Circular variable reference detected: {name}"),
      Why::NotFound(name) => format!("Variable reference not found: {name}"),
      Why::BadHex(text) => format!("Invalid hex color: {text}"),
      Why::BadValue(text) => format!("Invalid color value: {text}"),
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
  Rejected(Fault),
  Painted(Box<Painted>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
  Failed(usize),
  NotFound,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
  Loaded,
  Invalid(Fault),
  NoTheme,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
  Builtin(usize),
  File(usize, Box<Painted>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
  pub theme: Pick,
  pub warned: bool,
  pub cause: Option<Cause>,
  pub clashes: Vec<(usize, usize)>,
  pub broken: Vec<usize>,
  pub outcomes: Vec<Outcome>,
}

#[must_use]
pub fn load(file: &ThemeFile<'_>) -> Parsed {
  let mut w = Writer::new();
  put_file(w.tag(0), file);
  Entry::Theme.evaluate(&mut w, get_parsed)
}

#[must_use]
pub fn resolve(name: &str, sources: &[Source<'_>]) -> Resolution {
  let mut w = Writer::new();
  w.tag(1).str(name).count(sources.len());
  for source in sources {
    w.bool(source.custom);
    w.optional(source.stem, Writer::str);
    w.optional(source.file.as_ref(), put_file);
  }
  let resolution = Entry::Theme.evaluate(&mut w, get_resolution);
  expect_core(
    Entry::Theme,
    resolution.ok_or(WireError::malformed(
      "a builtin, or a file with its palette",
    )),
  )
}

#[must_use]
pub fn shipped(index: u32) -> Vec<[u8; 3]> {
  Entry::Theme.evaluate(Writer::new().tag(2).tag(index), |r| r.list(get_rgb))
}

fn get_resolution(r: &mut Reader<'_>) -> Result<Option<Resolution>, WireError> {
  let theme = r.u32()?;
  let warned = r.bool()?;
  let cause = r.optional(|r| {
    Ok(match r.tag_of(2, "a cause")? {
      0 => Cause::Failed(r.count()?),
      _ => Cause::NotFound,
    })
  })?;
  let clashes = r.list(|r| Ok((r.count()?, r.count()?)))?;
  let broken = r.list(Reader::count)?;
  let outcomes = r.list(|r| {
    Ok(match r.tag_of(3, "an outcome")? {
      0 => Outcome::Loaded,
      1 => Outcome::Invalid(get_fault(r)?),
      _ => Outcome::NoTheme,
    })
  })?;
  let picked = r.optional(get_parsed)?;
  let theme = match (theme.checked_sub(3), picked) {
    (None, None) => Pick::Builtin(usize::try_from(theme).unwrap_or(0)),
    (Some(at), Some(Parsed::Painted(palette))) => {
      Pick::File(usize::try_from(at).unwrap_or(usize::MAX), palette)
    }
    (None | Some(_), Some(Parsed::Rejected(_)) | None) | (None, Some(Parsed::Painted(_))) => {
      return Ok(None);
    }
  };
  Ok(Some(Resolution {
    theme,
    warned,
    cause,
    clashes,
    broken,
    outcomes,
  }))
}

fn put_json<'a>(w: &'a mut Writer, json: Json<'_>) -> &'a mut Writer {
  match json {
    Json::Str { text, var } => {
      w.tag(0).str(text);
      w.optional(var, Writer::count);
    }
    Json::Num(text) => {
      w.tag(1).str(text);
    }
    Json::Other(text) => {
      w.tag(2).str(text);
    }
  }
  w
}

fn put_file<'a>(w: &'a mut Writer, file: &ThemeFile<'_>) -> &'a mut Writer {
  w.str(file.name).count(file.vars.len());
  for &(name, value) in &file.vars {
    w.str(name);
    put_json(w, value);
  }
  w.count(file.colors.len());
  for &(key, token, value) in &file.colors {
    w.str(key);
    w.optional(token, Writer::u32);
    put_json(w, value);
  }
  for value in file.export {
    w.optional(value, put_json);
  }
  w
}

fn get_mrgb(r: &mut Reader<'_>) -> Result<Option<[u8; 3]>, WireError> {
  r.optional(get_rgb)
}

fn get_why(r: &mut Reader<'_>) -> Result<Why, WireError> {
  let tag = r.tag_of(4, "why a value is no color")?;
  let text = r.str()?.to_string();
  Ok(match tag {
    0 => Why::Circular(text),
    1 => Why::NotFound(text),
    2 => Why::BadHex(text),
    _ => Why::BadValue(text),
  })
}

fn get_fault(r: &mut Reader<'_>) -> Result<Fault, WireError> {
  Ok(match r.tag_of(4, "why a file is invalid")? {
    0 => Fault::Unknown(r.str()?.to_string()),
    1 => Fault::InColor(r.str()?.to_string(), get_why(r)?),
    2 => Fault::Missing(r.list(Reader::u32)?),
    _ => {
      let at = usize::try_from(r.tag_of(3, "an export background")?).unwrap_or(0);
      Fault::InExport(at, get_why(r)?)
    }
  })
}

fn get_value(r: &mut Reader<'_>) -> Result<Value, WireError> {
  Ok(match r.tag_of(3, "a value")? {
    0 => Value::Default,
    1 => Value::Indexed(
      u8::try_from(r.u32()?).map_err(|_| WireError::malformed("an xterm-256 index"))?,
    ),
    _ => Value::Rgb(get_rgb(r)?),
  })
}

fn get_parsed(r: &mut Reader<'_>) -> Result<Parsed, WireError> {
  if r.tag_of(2, "a parse")? == 0 {
    return Ok(Parsed::Rejected(get_fault(r)?));
  }
  let values = r.array("a value per token", get_value)?;
  let paints = r.array("a value per token", get_rgb)?;
  let light = r.bool()?;
  let declared = get_mrgb(r)?;
  let export = [get_mrgb(r)?, get_mrgb(r)?, get_mrgb(r)?];
  Ok(Parsed::Painted(Box::new(Painted {
    values,
    paints,
    light,
    declared,
    export,
  })))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_answers() {
    let file = ThemeFile {
      name: "x",
      vars: Vec::new(),
      colors: vec![("zz", None, Json::Num("3"))],
      export: [None, None, None],
    };
    assert_eq!(load(&file), Parsed::Rejected(Fault::Unknown("zz".into())));
    assert_eq!(
      resolve("dusk", &[]),
      Resolution {
        theme: Pick::Builtin(0),
        warned: true,
        cause: Some(Cause::NotFound),
        clashes: Vec::new(),
        broken: Vec::new(),
        outcomes: Vec::new(),
      }
    );
    assert_eq!(shipped(0).len(), 59);
  }
}
