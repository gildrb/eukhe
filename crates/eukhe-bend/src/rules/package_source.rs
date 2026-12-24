use crate::wire::{read_optional_string, read_string, Reader, WireError, Writer};
use crate::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
  GitHost,
  GitPath,
  GitRef,
  CloneUrl,
  NpmSpec,
  NpmName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defect {
  Empty,
  EmptySegment,
  DotSegment,
  DrivePrefix,
  Backslash,
  ControlCharacter,
  LeadingDash,
  Slash,
}

impl std::fmt::Display for Part {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&part_text(*self))
  }
}

impl std::fmt::Display for Defect {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&defect_text(*self))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flaw {
  pub part: Part,
  pub defect: Defect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Npm {
  pub spec: String,
  pub name: String,
  pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Git {
  pub repo: String,
  pub host: String,
  pub path: String,
  pub r#ref: Option<String>,
  pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
  Npm(Npm),
  Git(Git),
  Local(String),
}

const SOURCE: u32 = 0;
const GIT: u32 = 1;
const LOCAL: u32 = 2;
const NPM_SPEC: u32 = 3;
const PART: u32 = 4;
const DEFECT: u32 = 5;
const ERROR: u32 = 6;

/// # Errors
pub fn source(text: &str) -> Result<Source, Flaw> {
  Entry::PackageSource.evaluate(Writer::new().tag(SOURCE).str(text), |reader| {
    Ok(if reader.tag_of(2, "a source answer")? == 0 {
      Ok(match reader.tag_of(3, "a source kind")? {
        0 => Source::Npm(Npm {
          spec: reader.str()?.to_string(),
          name: reader.str()?.to_string(),
          pinned: reader.bool()?,
        }),
        1 => Source::Git(read_git(reader)?),
        _ => Source::Local(reader.str()?.to_string()),
      })
    } else {
      Err(read_flaw(reader)?)
    })
  })
}

/// # Errors
pub fn git(text: &str) -> Result<Option<Git>, Flaw> {
  Entry::PackageSource.evaluate(Writer::new().tag(GIT).str(text), |reader| {
    Ok(match reader.tag_of(3, "a git answer")? {
      0 => Ok(None),
      1 => Ok(Some(read_git(reader)?)),
      _ => Err(read_flaw(reader)?),
    })
  })
}

#[must_use]
pub fn is_local(text: &str) -> bool {
  Entry::PackageSource.evaluate(Writer::new().tag(LOCAL).str(text), crate::wire::read_bool)
}

#[must_use]
pub fn npm_spec(text: &str) -> (String, Option<String>) {
  Entry::PackageSource.evaluate(Writer::new().tag(NPM_SPEC).str(text), |reader| {
    Ok((read_string(reader)?, read_optional_string(reader)?))
  })
}

#[must_use]
pub fn part_text(part: Part) -> String {
  let mut writer = Writer::new();
  put_part(writer.tag(PART), part);
  Entry::PackageSource.evaluate(&mut writer, read_string)
}

#[must_use]
pub fn defect_text(defect: Defect) -> String {
  let mut writer = Writer::new();
  put_defect(writer.tag(DEFECT), defect);
  Entry::PackageSource.evaluate(&mut writer, read_string)
}

#[must_use]
pub fn error_text(input: &str, flaw: Flaw) -> String {
  let mut writer = Writer::new();
  put_defect(
    put_part(writer.tag(ERROR).str(input), flaw.part),
    flaw.defect,
  );
  Entry::PackageSource.evaluate(&mut writer, read_string)
}

fn put_part(writer: &mut Writer, part: Part) -> &mut Writer {
  writer.tag(part as u32)
}

fn put_defect(writer: &mut Writer, defect: Defect) -> &mut Writer {
  writer.tag(defect as u32)
}

fn read_git(reader: &mut Reader<'_>) -> Result<Git, WireError> {
  Ok(Git {
    repo: reader.str()?.to_string(),
    host: reader.str()?.to_string(),
    path: reader.str()?.to_string(),
    r#ref: read_optional_string(reader)?,
    pinned: reader.bool()?,
  })
}

fn read_flaw(reader: &mut Reader<'_>) -> Result<Flaw, WireError> {
  let part = reader.choice(
    "a source part",
    &[
      Part::GitHost,
      Part::GitPath,
      Part::GitRef,
      Part::CloneUrl,
      Part::NpmSpec,
      Part::NpmName,
    ],
  )?;
  let defect = reader.choice(
    "a source defect",
    &[
      Defect::Empty,
      Defect::EmptySegment,
      Defect::DotSegment,
      Defect::DrivePrefix,
      Defect::Backslash,
      Defect::ControlCharacter,
      Defect::LeadingDash,
      Defect::Slash,
    ],
  )?;
  Ok(Flaw { part, defect })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_reads_package_sources() {
    assert_eq!(
      source("npm:@scope/pkg@1.2.3"),
      Ok(Source::Npm(Npm {
        spec: "@scope/pkg@1.2.3".to_string(),
        name: "@scope/pkg".to_string(),
        pinned: true,
      }))
    );
    assert_eq!(
      git("git:github.com/user/repo@v1"),
      Ok(Some(Git {
        repo: "https://github.com/user/repo".to_string(),
        host: "github.com".to_string(),
        path: "user/repo".to_string(),
        r#ref: Some("v1".to_string()),
        pinned: true,
      }))
    );
    assert_eq!(
      source("git:git@h.io:../x/y"),
      Err(Flaw {
        part: Part::GitPath,
        defect: Defect::DotSegment,
      })
    );
    assert_eq!(source("./pkg"), Ok(Source::Local("./pkg".to_string())));
    assert!(!is_local(" ssh:x"));
    assert_eq!(npm_spec("pkg@"), ("pkg@".to_string(), None));
    assert_eq!(
      error_text(
        "npm:-x",
        Flaw {
          part: Part::NpmSpec,
          defect: Defect::LeadingDash,
        }
      ),
      "Invalid package source npm:-x: npm spec starts with '-'"
    );
  }
}
