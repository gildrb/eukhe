use super::*;

/// The pin file names one uv release with a sha256 for every build
/// Eukhe fetches, and one `CPython` with a download (url and sha256)
/// for every platform: macOS and Linux, both architectures, the same
/// version.
#[test]
fn the_pin_file_pins_every_platform_to_one_version() {
  let pin = pin();
  let hex64 = |text: &str| text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit());
  let targets: Vec<&str> = pin.uv.sha256.keys().map(String::as_str).collect();
  assert_eq!(
    targets,
    [
      "aarch64-apple-darwin",
      "aarch64-unknown-linux-musl",
      "x86_64-apple-darwin",
      "x86_64-unknown-linux-musl"
    ]
  );
  assert!(pin.uv.sha256.values().all(|sha| hex64(sha)));
  assert!(uv_target().is_some_and(|target| pin.uv.sha256.contains_key(target)));
  let downloads = pin.python.downloads.as_object().expect("an object");
  let mut platforms = Vec::new();
  let parts: Vec<u64> = pin
    .python
    .version
    .split('.')
    .map(|part| part.parse().expect("a number"))
    .collect();
  for (key, download) in downloads {
    assert!(
      key.starts_with(&format!("cpython-{}-", pin.python.version)),
      "{key}"
    );
    let field = |name: &str| download[name].as_str().unwrap_or_default().to_owned();
    assert_eq!(
      [&download["major"], &download["minor"], &download["patch"]].map(serde_json::Value::as_u64),
      [Some(parts[0]), Some(parts[1]), Some(parts[2])]
    );
    assert!(hex64(&field("sha256")), "{key}");
    assert!(
      field("url")
        .starts_with("https://github.com/astral-sh/python-build-standalone/releases/download/")
        && field("url").contains(&format!("cpython-{}%2B", pin.python.version)),
      "{key}"
    );
    platforms.push(format!(
      "{}-{}-{}",
      field("os"),
      download["arch"]["family"].as_str().unwrap_or_default(),
      field("libc")
    ));
  }
  assert_eq!(
    platforms,
    [
      "darwin-aarch64-none",
      "darwin-x86_64-none",
      "linux-aarch64-gnu",
      "linux-aarch64-musl",
      "linux-x86_64-gnu",
      "linux-x86_64-musl"
    ]
  );
}

/// A uv archive unpacks to its `uv` file, executable; an archive
/// without one is refused.
#[test]
fn the_uv_archive_unpacks_to_an_executable() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let archive = |files: &[(&str, &[u8])]| -> anyhow::Result<Vec<u8>> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (name, body) in files {
      let mut header = tar::Header::new_gnu();
      header.set_size(body.len() as u64);
      header.set_mode(0o644);
      header.set_cksum();
      tar.append_data(&mut header, name, *body)?;
    }
    Ok(tar.into_inner()?.finish()?)
  };
  let dest = dir.path().join("uv").join("1.0").join("uv");
  std::fs::create_dir_all(dest.parent().expect("a parent"))?;
  std::fs::write(dest.with_file_name("uv.1.part"), "a dead attempt's")?;
  unpack_uv(
    &archive(&[("uv-x/uvx", b"other"), ("uv-x/uv", b"#!/bin/sh\n")])?,
    &dest,
  )?;
  assert_eq!(std::fs::read(&dest)?, b"#!/bin/sh\n");
  assert!(crate::platform::perms::is_executable(&dest));
  assert_eq!(
    std::fs::read_dir(dest.parent().expect("a parent"))?.count(),
    1,
    "no staged file is left"
  );
  let error =
    unpack_uv(&archive(&[("uv-x/uvx", b"other")])?, &dest).expect_err("no uv in the archive");
  assert_eq!(error.to_string(), "the uv archive holds no `uv` file");
  Ok(())
}

/// A download is reached at its first answer, the redirect: a server
/// that redirects and then never answers the redirected request still
/// tells the open the machine is online.
#[tokio::test]
async fn a_download_is_reached_at_its_redirect() -> anyhow::Result<()> {
  use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
  let port = listener.local_addr()?.port();
  let redirect = format!(
    "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{port}/asset\r\ncontent-length: 0\r\n\r\n"
  );
  let server = tokio::spawn(async move {
    let mut held = Vec::new();
    loop {
      let (mut stream, _) = listener.accept().await.expect("a connection");
      let mut request = [0_u8; 1024];
      let read = stream.read(&mut request).await.expect("the request");
      if request[..read].starts_with(b"GET /uv ") {
        stream
          .write_all(redirect.as_bytes())
          .await
          .expect("the redirect is sent");
      }
      // The redirected request gets no answer.
      held.push(stream);
    }
  });
  let reached = Arc::new(tokio::sync::Notify::new());
  let on_reached: Reached = {
    let reached = Arc::clone(&reached);
    Arc::new(move || reached.notify_one())
  };
  let url = format!("http://127.0.0.1:{port}/uv");
  tokio::select! {
      downloaded = download(&url, &on_reached) => panic!("the asset is never answered: {downloaded:?}"),
      () = reached.notified() => {}
  }
  server.abort();
  Ok(())
}
