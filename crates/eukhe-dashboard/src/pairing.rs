use std::fmt;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use anyhow::Context;
use eukhe_bend::wire::{Reader, WireError, Writer, STR_MAX};
use eukhe_bend::{decide, expect_core, Entry, Error, Stepper};
use subtle::ConstantTimeEq;

const TOKEN_BYTES: usize = 32;

#[derive(Clone, PartialEq, Eq)]
pub struct PairingToken([u8; TOKEN_BYTES]);

impl fmt::Debug for PairingToken {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str("PairingToken(..)")
  }
}

impl PairingToken {
  fn fresh() -> anyhow::Result<Self> {
    let mut bytes = [0; TOKEN_BYTES];
    getrandom::fill(&mut bytes)
      .map_err(|error| anyhow::anyhow!("get random bytes for the pairing token: {error}"))?;
    Ok(Self(bytes))
  }

  #[must_use]
  pub fn secret_hex(&self) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(TOKEN_BYTES * 2);
    for byte in self.0 {
      hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
      hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
  }

  fn same(&self, other: &Self) -> bool {
    bool::from(self.0.ct_eq(&other.0))
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
  Keep,
  Rotate,
}

/// # Errors
pub fn pairing_token(path: &Path, rotation: Rotation) -> anyhow::Result<PairingToken> {
  let disk = Disk::of(path, std::fs::read_to_string(path));
  let mode = match &disk {
    Disk::Text(_) => std::fs::metadata(path)
      .with_context(|| format!("read the mode of {}", path.display()))?
      .permissions()
      .mode(),
    Disk::Missing | Disk::Unreadable(_) => 0,
  };
  let keep = decide(
    Entry::Dash,
    |writer| {
      writer.tag(2).tag(match rotation {
        Rotation::Keep => 0,
        Rotation::Rotate => 1,
      });
      disk.spell(writer);
      writer.nat(u64::from(mode));
    },
    |reader| reader.tag_of(5, "a start choice"),
  );
  match (keep, disk) {
    (0, _) => store_fresh(path),
    (1 | 2, disk) => {
      let token = stored(&disk).unwrap_or_else(|| inconsistent("a stored token"));
      if keep == 2 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
          .with_context(|| format!("make {} private", path.display()))?;
      }
      Ok(token)
    }
    (3, Disk::Unreadable(error)) => Err(error).with_context(|| format!("read {}", path.display())),
    (3, Disk::Missing | Disk::Text(_)) => inconsistent("an unreadable file"),
    (4.., _) => Err(anyhow::anyhow!(
      "{} holds no pairing token: run `eukhe dashboard --rotate-token` to make a new one",
      path.display()
    )),
  }
}

fn store_fresh(path: &Path) -> anyhow::Result<PairingToken> {
  let token = PairingToken::fresh()?;
  write_private(path, format!("{}\n", token.secret_hex()).as_bytes())?;
  Ok(token)
}

/// # Errors
pub(crate) fn write_private(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
  let folder = path
    .parent()
    .with_context(|| format!("{} has no folder", path.display()))?;
  std::fs::create_dir_all(folder).with_context(|| format!("create {}", folder.display()))?;
  let name = path
    .file_name()
    .with_context(|| format!("{} has no file name", path.display()))?
    .to_string_lossy();
  let staging = folder.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
  let written = std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .mode(0o600)
    .open(&staging)
    .and_then(|mut file| {
      file.write_all(contents)?;
      file.sync_all()
    })
    .and_then(|()| std::fs::rename(&staging, path));
  if let Err(error) = written {
    if let Err(cleanup) = std::fs::remove_file(&staging) {
      if cleanup.kind() != std::io::ErrorKind::NotFound {
        tracing::warn!(path = %staging.display(), error = %cleanup, "could not remove a staging file");
      }
    }
    return Err(error).with_context(|| format!("write {}", path.display()));
  }
  Ok(())
}

/// # Errors
pub fn opener_page(path: &Path, url: &str) -> anyhow::Result<()> {
  let url = url
    .replace('&', "&amp;")
    .replace('"', "&quot;")
    .replace('<', "&lt;");
  let page = format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<meta name=\"referrer\" content=\"no-referrer\">\n<meta http-equiv=\"refresh\" content=\"0;url={url}\">\n<title>eukhe dashboard</title>\n<a href=\"{url}\">Open the eukhe dashboard</a>\n"
    );
  write_private(path, page.as_bytes())
}

pub(crate) enum Disk {
  Missing,
  Unreadable(std::io::Error),
  Text(String),
}

impl Disk {
  fn of(path: &Path, read: std::io::Result<String>) -> Disk {
    match read {
      Ok(text) => Disk::Text(text),
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => Disk::Missing,
      Err(error) => {
        tracing::warn!(path = %path.display(), %error, "could not read the pairing token");
        Disk::Unreadable(error)
      }
    }
  }

  pub(crate) async fn read(path: &Path) -> Disk {
    Disk::of(path, tokio::fs::read_to_string(path).await)
  }

  fn spell(&self, writer: &mut Writer) {
    match self {
      Disk::Missing => writer.tag(0),
      Disk::Unreadable(_) => writer.tag(1),
      Disk::Text(text) if text.chars().count() <= STR_MAX => writer.tag(2).str(text),
      Disk::Text(_) => writer.tag(3),
    };
  }
}

fn said(writer: &mut Writer, text: &str) {
  if text.chars().count() <= STR_MAX {
    writer.tag(0).str(text);
  } else {
    writer.tag(1);
  }
}

pub(crate) enum First {
  NoText,
  NotPairing,
  Pair(String),
}

fn inconsistent<T>(expected: &'static str) -> T {
  expect_core(
    Entry::Dash,
    Err::<T, Error>(Error::Wire(WireError::Malformed { at: 0, expected })),
  )
}

fn read_token(reader: &mut Reader<'_>, tags: u32) -> Result<Option<PairingToken>, WireError> {
  let bad = WireError::Malformed {
    at: 0,
    expected: "the 32 bytes of a token",
  };
  match reader.tag_of(tags, "a token")? {
    0 => {
      if reader.count()? != TOKEN_BYTES {
        return Err(bad);
      }
      let mut bytes = [0; TOKEN_BYTES];
      for byte in &mut bytes {
        *byte = u8::try_from(reader.nat()?).map_err(|_| bad.clone())?;
      }
      Ok(Some(PairingToken(bytes)))
    }
    1.. => Ok(None),
  }
}

fn presented(text: &str) -> Option<PairingToken> {
  decide(
    Entry::Dash,
    |writer| {
      writer.tag(0);
      said(writer, text);
    },
    |reader| read_token(reader, 3),
  )
}

fn stored(disk: &Disk) -> Option<PairingToken> {
  decide(
    Entry::Dash,
    |writer| {
      writer.tag(1);
      disk.spell(writer);
    },
    |reader| read_token(reader, 2),
  )
}

fn equal(presented: Option<&PairingToken>, stored: Option<&PairingToken>) -> bool {
  presented
    .zip(stored)
    .is_some_and(|(presented, stored)| presented.same(stored))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
  Paired,
  Run,
  Refuse(String),
  Closed,
}

#[derive(Debug)]
pub(crate) struct Gate {
  stepper: Stepper,
  presented: Option<PairingToken>,
}

impl Gate {
  pub(crate) fn open() -> Gate {
    let opened = Stepper::open_with(Entry::Dash, |_| {}, |_| Ok(()));
    let (stepper, ()) = expect_core(Entry::Dash, opened);
    Gate {
      stepper,
      presented: None,
    }
  }

  pub(crate) fn first(&mut self, first: &First, disk: &Disk) -> Verdict {
    self.seal(disk, Some(first))
  }

  pub(crate) fn frame(&mut self, disk: &Disk) -> Verdict {
    self.seal(disk, /*first*/ None)
  }

  fn seal(&mut self, disk: &Disk, first: Option<&First>) -> Verdict {
    self.stepper.decide(
      |event| {
        match first {
          Some(First::NoText) => {
            self.presented = None;
            event.tag(0).tag(0);
          }
          Some(First::NotPairing) => {
            self.presented = None;
            event.tag(0).tag(1);
          }
          Some(First::Pair(text)) => {
            self.presented = presented(text);
            event.tag(0).tag(2);
            said(event, text);
          }
          None => {
            event.tag(1);
          }
        }
        disk.spell(event);
        event.bool(equal(self.presented.as_ref(), stored(disk).as_ref()));
      },
      |reader| {
        Ok(match reader.tag_of(4, "a verdict")? {
          0 => Verdict::Paired,
          1 => Verdict::Run,
          2 => Verdict::Refuse(reader.str()?.to_owned()),
          3.. => Verdict::Closed,
        })
      },
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_opener_page_is_private_and_redirects() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("dashboard-open.html");
    opener_page(&path, "http://127.0.0.1:8377/#token=ab").expect("written");
    assert_eq!(
            (
                std::fs::metadata(&path).expect("metadata").permissions().mode() & 0o777,
                std::fs::read_to_string(&path).expect("read"),
            ),
            (
                0o600,
                "<!doctype html>\n<meta charset=\"utf-8\">\n<meta name=\"referrer\" content=\"no-referrer\">\n<meta http-equiv=\"refresh\" content=\"0;url=http://127.0.0.1:8377/#token=ab\">\n<title>eukhe dashboard</title>\n<a href=\"http://127.0.0.1:8377/#token=ab\">Open the eukhe dashboard</a>\n".to_string()
            )
        );
  }

  #[test]
  fn a_token_is_kept_private_until_rotated() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("agent").join("dashboard-token");
    let first = pairing_token(&path, Rotation::Keep).expect("made");
    let mode = |path: &Path| {
      std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
    };
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let kept = pairing_token(&path, Rotation::Keep).expect("kept");
    let kept_mode = mode(&path);
    let rotated = pairing_token(&path, Rotation::Rotate).expect("rotated");
    let stored = std::fs::read_to_string(&path).expect("stored");
    let leftovers: Vec<_> = std::fs::read_dir(path.parent().expect("folder"))
      .expect("list")
      .map(|entry| entry.expect("entry").file_name())
      .collect();
    assert_eq!(
      (
        kept == first,
        kept_mode,
        rotated == first,
        mode(&path),
        stored,
        leftovers,
        format!("{rotated:?}"),
      ),
      (
        true,
        0o600,
        false,
        0o600,
        format!("{}\n", rotated.secret_hex()),
        vec![std::ffi::OsString::from("dashboard-token")],
        "PairingToken(..)".to_string(),
      )
    );
  }

  #[test]
  fn a_damaged_file_is_an_error_without_its_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("dashboard-token");
    std::fs::write(&path, "secret-but-not-a-token\n").expect("write");
    let error = format!(
      "{:#}",
      pairing_token(&path, Rotation::Keep).expect_err("damaged")
    );
    assert_eq!(
      error,
      format!(
        "{} holds no pairing token: run `eukhe dashboard --rotate-token` to make a new one",
        path.display()
      )
    );
  }

  #[tokio::test]
  async fn a_socket_runs_only_while_its_token_is_the_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("dashboard-token");
    let mut unset = Gate::open();
    let none = unset.first(
      &First::Pair(PairingToken([1; TOKEN_BYTES]).secret_hex()),
      &Disk::read(&path).await,
    );
    let first = pairing_token(&path, Rotation::Keep).expect("made");
    let mut tab = Gate::open();
    let mut run = vec![tab.first(&First::Pair(first.secret_hex()), &Disk::read(&path).await)];
    run.push(tab.frame(&Disk::read(&path).await));
    let second = pairing_token(&path, Rotation::Rotate).expect("rotated");
    run.push(tab.frame(&Disk::read(&path).await));
    run.push(tab.frame(&Disk::read(&path).await));
    let mut old = Gate::open();
    let mut junk = Gate::open();
    let mut fresh = Gate::open();
    let wrong =
      "this pairing link is not valid any more: open the link that `eukhe dashboard` prints";
    assert_eq!(
      (
        none,
        run,
        old.first(&First::Pair(first.secret_hex()), &Disk::read(&path).await),
        junk.first(&First::Pair("x".to_owned()), &Disk::read(&path).await),
        junk.frame(&Disk::read(&path).await),
        fresh.first(
          &First::Pair(second.secret_hex().to_uppercase()),
          &Disk::read(&path).await
        ),
        fresh.frame(&Disk::read(&path).await),
      ),
      (
        Verdict::Refuse("the dashboard has no pairing token: restart `eukhe dashboard`".to_owned()),
        vec![
          Verdict::Paired,
          Verdict::Run,
          Verdict::Refuse(wrong.to_owned()),
          Verdict::Closed
        ],
        Verdict::Refuse(wrong.to_owned()),
        Verdict::Refuse(wrong.to_owned()),
        Verdict::Closed,
        Verdict::Paired,
        Verdict::Run,
      )
    );
  }
}
