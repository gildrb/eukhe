use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::{self, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::ChildStderr;

use super::{text, Blob, Content, Store, UndoError, FILE_CAP_BYTES, SYMLINK_MODE};

impl Store {
  pub(in super::super) async fn read_blobs<'a>(
    &self,
    mut writes: impl Iterator<Item = Result<(PathBuf, &'a Blob), UndoError>>,
    mut write: impl FnMut(&Path, &Blob, Content<'_>) -> Result<(), UndoError>,
  ) -> Result<(), UndoError> {
    let Some(first) = writes.next().transpose()? else {
      return Ok(());
    };
    let mut child = self
      .command(&["--literal-pathspecs"], &["cat-file", "--batch"])
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::piped())
      .kill_on_drop(true)
      .spawn()?;
    let (Some(mut input), Some(output), Some(stderr)) =
      (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
      return Err(UndoError::git("git cat-file: missing pipe"));
    };
    let transfer = async move {
      let mut output = BufReader::new(output);
      let mut line = String::with_capacity(96);
      let mut content = Vec::new();
      for item in std::iter::once(Ok(first)).chain(writes) {
        let (path, blob) = item?;
        let oid = blob.oid.as_str();
        if !matches!(oid.len(), 40 | 64) || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
          return Err(UndoError::git("git cat-file: invalid object ID"));
        }
        line.clear();
        line.push_str(oid);
        line.push('\n');
        input.write_all(line.as_bytes()).await?;
        line.clear();
        (&mut output).take(96).read_line(&mut line).await?;
        let size = blob_size(&line, oid)?;
        let body = if size > FILE_CAP_BYTES {
          if blob.mode == SYMLINK_MODE {
            return Err(UndoError::git("git cat-file: oversized symlink"));
          }
          Content::Spilled(spill(&mut output, &path, size).await?)
        } else {
          let size = usize::try_from(size)
            .map_err(|_| UndoError::git("git cat-file: invalid blob length"))?;
          if size > content.len() {
            content.reserve_exact(size - content.len());
            content.resize(size, 0);
          }
          output.read_exact(&mut content[..size]).await?;
          Content::Bytes(&content[..size])
        };
        if output.read_u8().await? != b'\n' {
          return Err(UndoError::git("git cat-file: missing blob terminator"));
        }
        write(&path, blob, body)?;
      }
      drop(input);
      if !output.fill_buf().await?.is_empty() {
        return Err(UndoError::git("git cat-file: unexpected trailing data"));
      }
      Ok(())
    };
    let (result, errors, status) = tokio::join!(transfer, drain(stderr), child.wait());
    let status = status?;
    let errors = errors?;
    if !status.success() {
      return Err(UndoError::Git {
        detail: format!("git cat-file: {}", text(&errors)),
        status: status.code(),
      });
    }
    result
  }
}

async fn spill(
  output: &mut (impl io::AsyncRead + Unpin),
  path: &Path,
  size: u64,
) -> Result<tempfile::TempPath, UndoError> {
  let parent = path
    .parent()
    .ok_or_else(|| UndoError::git("snapshot path without a parent"))?;
  let (file, temp) = tempfile::NamedTempFile::new_in(parent)?.into_parts();
  let mut file = tokio::fs::File::from_std(file);
  if io::copy(&mut output.take(size), &mut file).await? != size {
    return Err(UndoError::git("git cat-file: truncated blob"));
  }
  file.flush().await?;
  Ok(temp)
}

fn blob_size(line: &str, oid: &str) -> Result<u64, UndoError> {
  let fields = line.strip_suffix('\n').and_then(|s| s.strip_prefix(oid));
  if fields == Some(" missing") {
    return Err(UndoError::git(&format!("git cat-file: missing blob {oid}")));
  }
  fields
    .and_then(|s| s.strip_prefix(" blob "))
    .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
    .and_then(|s| s.parse::<u64>().ok())
    .ok_or_else(|| UndoError::git("git cat-file: invalid blob header"))
}

async fn drain(mut stderr: ChildStderr) -> io::Result<Vec<u8>> {
  let mut errors = Vec::new();
  (&mut stderr).take(8192).read_to_end(&mut errors).await?;
  io::copy(&mut stderr, &mut io::sink()).await?;
  Ok(errors)
}
