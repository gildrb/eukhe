use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use anyhow::Result;

use super::access::{current_uid, PeerRule, PeerRules, PeerVerdict, ServerVerdict};

pub const ENDPOINTS_ARE_FILES: bool = cfg!(not(target_os = "linux"));

pub trait TransportStream: Send + Sync {
  fn split(self: Box<Self>) -> (Box<dyn AsyncReadHalf>, Box<dyn AsyncWriteHalf>);
}

pub trait AsyncReadHalf: tokio::io::AsyncRead + Unpin + Send {}
impl<T> AsyncReadHalf for T where T: tokio::io::AsyncRead + Unpin + Send {}

pub trait AsyncWriteHalf: tokio::io::AsyncWrite + Unpin + Send {}
impl<T> AsyncWriteHalf for T where T: tokio::io::AsyncWrite + Unpin + Send {}

impl TransportStream for tokio::net::UnixStream {
  fn split(self: Box<Self>) -> (Box<dyn AsyncReadHalf>, Box<dyn AsyncWriteHalf>) {
    let (reader, writer) = tokio::net::UnixStream::into_split(*self);
    (Box::new(reader), Box::new(writer))
  }
}

pub type AcceptFuture<'a> =
  Pin<Box<dyn Future<Output = std::io::Result<Box<dyn TransportStream>>> + Send + 'a>>;

pub trait TransportListener: Send + Sync {
  fn accept(&self) -> AcceptFuture<'_>;
}

struct PeerListener {
  listener: tokio::net::UnixListener,
  peers: PeerRule,
  record: Option<PathBuf>,
}

impl Drop for PeerListener {
  fn drop(&mut self) {
    if let Some(record) = &self.record {
      if read_record(record) == std::process::id() {
        let _ = std::fs::remove_file(record);
      }
    }
  }
}

impl TransportListener for PeerListener {
  fn accept(&self) -> AcceptFuture<'_> {
    Box::pin(async move {
      let own_uid = current_uid();
      loop {
        let (stream, _address) = self.listener.accept().await?;
        match stream.peer_cred() {
          Ok(credentials) => match (self.peers)(credentials.uid(), own_uid) {
            PeerVerdict::Accept => {
              return Ok(Box::new(stream) as Box<dyn TransportStream>);
            }
            PeerVerdict::Drop => tracing::warn!(
              peer_uid = credentials.uid(),
              own_uid,
              "dropped a socket peer of another uid"
            ),
          },
          Err(error) => tracing::warn!(
              %error,
              "dropped a socket peer whose credentials cannot be read"
          ),
        }
      }
    })
  }
}

#[cfg(target_os = "linux")]
const MAX_ABSTRACT_NAME: usize = 107;

/// # Errors
#[cfg(target_os = "linux")]
fn abstract_address(path: &Path) -> std::io::Result<PathBuf> {
  use std::os::unix::ffi::{OsStrExt, OsStringExt};
  let bytes = path.as_os_str().as_bytes();
  if bytes.len() > MAX_ABSTRACT_NAME {
    return Err(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      format!(
        "socket path exceeds the {MAX_ABSTRACT_NAME}-byte limit of an abstract socket name: {}",
        path.display()
      ),
    ));
  }
  let mut name = Vec::with_capacity(bytes.len() + 1);
  name.push(0);
  name.extend_from_slice(bytes);
  Ok(PathBuf::from(std::ffi::OsString::from_vec(name)))
}

#[cfg(target_os = "linux")]
fn abstract_std_address(path: &Path) -> std::io::Result<std::os::unix::net::SocketAddr> {
  use std::os::linux::net::SocketAddrExt;
  use std::os::unix::ffi::OsStrExt;
  let address = abstract_address(path)?;
  std::os::unix::net::SocketAddr::from_abstract_name(&address.as_os_str().as_bytes()[1..])
}

#[cfg(target_os = "linux")]
const MAX_SUN_PATH: usize = 107;
#[cfg(not(target_os = "linux"))]
const MAX_SUN_PATH: usize = 103;

struct UnixSocketAddress {
  address: PathBuf,
  _dir: Option<std::fs::File>,
}

impl UnixSocketAddress {
  fn effective(&self) -> &Path {
    &self.address
  }

  fn new(path: &Path) -> std::io::Result<Self> {
    if path.as_os_str().len() <= MAX_SUN_PATH {
      return Ok(Self {
        address: path.to_path_buf(),
        _dir: None,
      });
    }
    #[cfg(target_os = "linux")]
    {
      let (address, dir) = Self::through_dir_fd(path)?;
      Ok(Self {
        address,
        _dir: Some(dir),
      })
    }
    #[cfg(not(target_os = "linux"))]
    {
      Err(too_long(path))
    }
  }

  #[cfg(target_os = "linux")]
  fn through_dir_fd(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    const O_PATH: i32 = 0o200_000;
    let (Some(name), Some(parent)) = (path.file_name(), path.parent()) else {
      return Err(too_long(path));
    };
    let dir = std::fs::OpenOptions::new()
      .read(true)
      .custom_flags(O_PATH)
      .open(parent)?;
    let address = PathBuf::from(format!(
      "/proc/self/fd/{}/{}",
      dir.as_raw_fd(),
      name.to_string_lossy()
    ));
    if address.as_os_str().len() > MAX_SUN_PATH {
      return Err(too_long(path));
    }
    Ok((address, dir))
  }
}

fn too_long(path: &Path) -> std::io::Error {
  std::io::Error::new(
    std::io::ErrorKind::InvalidInput,
    format!(
      "AF_UNIX socket path exceeds the {MAX_SUN_PATH}-byte limit: {}",
      path.display()
    ),
  )
}

#[cfg(target_os = "linux")]
pub const ENDPOINT_NAME_LIMIT: usize = MAX_ABSTRACT_NAME;
#[cfg(not(target_os = "linux"))]
pub const ENDPOINT_NAME_LIMIT: usize = MAX_SUN_PATH;

#[must_use]
pub fn is_addressable(path: &Path) -> bool {
  path.as_os_str().len() <= ENDPOINT_NAME_LIMIT
}

#[must_use]
pub fn endpoint_behind(path: &Path) -> std::borrow::Cow<'_, Path> {
  if is_addressable(path) {
    return std::borrow::Cow::Borrowed(path);
  }
  match std::fs::read_link(path) {
    Ok(target) => std::borrow::Cow::Owned(match path.parent() {
      Some(parent) if target.is_relative() => parent.join(target),
      _ => target,
    }),
    Err(_) => std::borrow::Cow::Borrowed(path),
  }
}

/// # Errors
pub async fn bind_transport(path: &Path, peers: PeerRule) -> Result<Box<dyn TransportListener>> {
  let listener = bind_tokio(path)?;
  let record = (!ENDPOINTS_ARE_FILES).then(|| record_path(path));
  Ok(Box::new(PeerListener {
    listener,
    peers,
    record,
  }))
}

/// # Errors
pub fn bind_tokio(path: &Path) -> std::io::Result<tokio::net::UnixListener> {
  #[cfg(target_os = "linux")]
  {
    let listener = tokio::net::UnixListener::bind(abstract_address(path)?)?;
    write_record(path)?;
    Ok(listener)
  }
  #[cfg(not(target_os = "linux"))]
  {
    tokio::net::UnixListener::bind(UnixSocketAddress::new(path)?.effective())
  }
}

/// # Errors
pub fn bind_std(path: &Path) -> std::io::Result<std::os::unix::net::UnixListener> {
  #[cfg(target_os = "linux")]
  {
    let listener = std::os::unix::net::UnixListener::bind_addr(&abstract_std_address(path)?)?;
    write_record(path)?;
    Ok(listener)
  }
  #[cfg(not(target_os = "linux"))]
  {
    std::os::unix::net::UnixListener::bind(UnixSocketAddress::new(path)?.effective())
  }
}

#[must_use]
pub fn record_path(path: &Path) -> PathBuf {
  let mut name = path.file_name().unwrap_or_default().to_os_string();
  name.push(".pid");
  path.with_file_name(name)
}

fn read_record(record: &Path) -> u32 {
  let is_file = std::fs::symlink_metadata(record).is_ok_and(|metadata| metadata.is_file());
  if !is_file {
    return 0;
  }
  std::fs::read_to_string(record)
    .ok()
    .and_then(|text| text.trim().parse().ok())
    .unwrap_or(0)
}

#[cfg(target_os = "linux")]
fn write_record(path: &Path) -> std::io::Result<()> {
  use std::io::Write;
  use std::os::unix::fs::OpenOptionsExt;
  let record = record_path(path);
  let mut name = record.file_name().unwrap_or_default().to_os_string();
  name.push(format!(".{}.tmp", std::process::id()));
  let staged = record.with_file_name(name);
  let mut file = std::fs::OpenOptions::new()
    .write(true)
    .create(true)
    .truncate(true)
    .mode(super::access::PRIVATE_FILE_MODE)
    .open(&staged)?;
  file.write_all(format!("{}\n", std::process::id()).as_bytes())?;
  drop(file);
  std::fs::rename(&staged, &record)
}

/// # Errors
pub async fn connect_tokio(path: &Path) -> std::io::Result<tokio::net::UnixStream> {
  connect_tokio_reached(&endpoint_behind(path))
    .await
    .map(|(stream, _)| stream)
}

async fn connect_tokio_reached(path: &Path) -> std::io::Result<(tokio::net::UnixStream, bool)> {
  if !is_addressable(path) && !super::endpoints::is_socket_file(path) {
    return Err(unnameable(path));
  }
  #[cfg(target_os = "linux")]
  {
    let abstract_error = match abstract_address(path) {
      Ok(address) => match tokio::net::UnixStream::connect(address).await {
        Ok(stream) => return Ok((stream, true)),
        Err(error) => error,
      },
      Err(error) => error,
    };
    allow_socket_file_fallback(path, abstract_error)?;
  }
  let stream = tokio::net::UnixStream::connect(UnixSocketAddress::new(path)?.effective()).await?;
  Ok((stream, false))
}

fn unnameable(path: &Path) -> std::io::Error {
  std::io::Error::new(
    std::io::ErrorKind::NotFound,
    format!(
      "nothing listens at {}: the path is too long to name an endpoint",
      path.display()
    ),
  )
}

#[cfg(target_os = "linux")]
fn allow_socket_file_fallback(path: &Path, abstract_error: std::io::Error) -> std::io::Result<()> {
  if super::endpoints::is_socket_file(path) {
    Ok(())
  } else {
    Err(no_endpoint(abstract_error))
  }
}

#[cfg(target_os = "linux")]
fn no_endpoint(error: std::io::Error) -> std::io::Error {
  if error.kind() == std::io::ErrorKind::ConnectionRefused {
    std::io::Error::from_raw_os_error(libc::ENOENT)
  } else {
    error
  }
}

/// # Errors
pub fn connect_std(path: &Path) -> std::io::Result<std::os::unix::net::UnixStream> {
  connect_std_reached(&endpoint_behind(path)).map(|(stream, _)| stream)
}

fn connect_std_reached(path: &Path) -> std::io::Result<(std::os::unix::net::UnixStream, bool)> {
  if !is_addressable(path) && !super::endpoints::is_socket_file(path) {
    return Err(unnameable(path));
  }
  #[cfg(target_os = "linux")]
  {
    let abstract_error = match abstract_std_address(path) {
      Ok(address) => match std::os::unix::net::UnixStream::connect_addr(&address) {
        Ok(stream) => return Ok((stream, true)),
        Err(error) => error,
      },
      Err(error) => error,
    };
    allow_socket_file_fallback(path, abstract_error)?;
  }
  let stream = std::os::unix::net::UnixStream::connect(UnixSocketAddress::new(path)?.effective())?;
  Ok((stream, false))
}

fn foreign_listener(path: &Path, uid: u32) -> std::io::Error {
  std::io::Error::new(
    std::io::ErrorKind::PermissionDenied,
    format!(
      "the socket {} is served by uid {uid}, not by this user (uid {})",
      path.display(),
      current_uid()
    ),
  )
}

const RECORD_WAIT: Duration = Duration::from_millis(500);
const RECORD_POLL: Duration = Duration::from_millis(10);

fn server_refusal(
  path: &Path,
  verdict: ServerVerdict,
  uid: u32,
  pid: u32,
  recorded: u32,
) -> std::io::Error {
  let why = match verdict {
        ServerVerdict::OtherUid => return foreign_listener(path, uid),
        ServerVerdict::Served => format!("the socket {} is served", path.display()),
        ServerVerdict::NoRecord => format!(
            "the socket {} is served by pid {pid}, but no Eukhe process is recorded for it in {}",
            path.display(),
            record_path(path).display()
        ),
        ServerVerdict::OtherPid => format!(
            "the socket {} is served by pid {pid}, not by the Eukhe process recorded for it (pid {recorded})",
            path.display()
        ),
    };
  std::io::Error::new(std::io::ErrorKind::PermissionDenied, why)
}

fn server_verdict(path: &Path, rules: PeerRules, uid: u32, pid: u32) -> (ServerVerdict, u32) {
  let recorded = read_record(&record_path(path));
  ((rules.server)(uid, current_uid(), pid, recorded), recorded)
}

fn record_pending(verdict: ServerVerdict) -> bool {
  matches!(verdict, ServerVerdict::NoRecord | ServerVerdict::OtherPid)
}

fn check_peer(path: &Path, rules: PeerRules, uid: u32) -> std::io::Result<()> {
  match (rules.peer)(uid, current_uid()) {
    PeerVerdict::Accept => Ok(()),
    PeerVerdict::Drop => Err(foreign_listener(path, uid)),
  }
}

async fn check_listener(
  path: &Path,
  rules: PeerRules,
  is_abstract: bool,
  uid: u32,
  pid: u32,
) -> std::io::Result<()> {
  if !is_abstract {
    return check_peer(path, rules, uid);
  }
  let deadline = tokio::time::Instant::now() + RECORD_WAIT;
  loop {
    let (verdict, recorded) = server_verdict(path, rules, uid, pid);
    match verdict {
      ServerVerdict::Served => return Ok(()),
      pending if record_pending(pending) && tokio::time::Instant::now() < deadline => {
        tokio::time::sleep(RECORD_POLL).await;
      }
      refused => return Err(server_refusal(path, refused, uid, pid, recorded)),
    }
  }
}

fn check_listener_blocking(
  path: &Path,
  rules: PeerRules,
  is_abstract: bool,
  uid: u32,
  pid: u32,
) -> std::io::Result<()> {
  if !is_abstract {
    return check_peer(path, rules, uid);
  }
  let deadline = std::time::Instant::now() + RECORD_WAIT;
  loop {
    let (verdict, recorded) = server_verdict(path, rules, uid, pid);
    match verdict {
      ServerVerdict::Served => return Ok(()),
      pending if record_pending(pending) && std::time::Instant::now() < deadline => {
        std::thread::sleep(RECORD_POLL);
      }
      refused => return Err(server_refusal(path, refused, uid, pid, recorded)),
    }
  }
}

/// # Errors
pub async fn connect_transport(path: &Path, rules: PeerRules) -> Result<Box<dyn TransportStream>> {
  let (stream, _pid) = connect_checked(path, rules).await?;
  Ok(Box::new(stream))
}

/// # Errors
pub async fn listener_pid(path: &Path, rules: PeerRules) -> std::io::Result<Option<u32>> {
  match connect_checked(path, rules).await {
    Ok((_stream, pid)) => Ok(Some(pid)),
    Err(error)
      if matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
      ) =>
    {
      Ok(None)
    }
    Err(error) => Err(error),
  }
}

async fn connect_checked(
  path: &Path,
  rules: PeerRules,
) -> std::io::Result<(tokio::net::UnixStream, u32)> {
  let endpoint = endpoint_behind(path);
  let path = endpoint.as_ref();
  let (stream, is_abstract) = connect_tokio_reached(path).await?;
  let credentials = stream.peer_cred()?;
  let pid = credentials
    .pid()
    .and_then(|pid| u32::try_from(pid).ok())
    .unwrap_or(0);
  check_listener(path, rules, is_abstract, credentials.uid(), pid).await?;
  Ok((stream, pid))
}

fn std_peer_credentials(stream: &std::os::unix::net::UnixStream) -> std::io::Result<(u32, u32)> {
  #[cfg(any(target_os = "linux", target_os = "android"))]
  {
    nix::sys::socket::getsockopt(stream, nix::sys::socket::sockopt::PeerCredentials)
      .map(|credentials| {
        (
          credentials.uid(),
          u32::try_from(credentials.pid()).unwrap_or(0),
        )
      })
      .map_err(std::io::Error::from)
  }
  #[cfg(not(any(target_os = "linux", target_os = "android")))]
  {
    nix::unistd::getpeereid(stream)
      .map(|(uid, _gid)| (uid.as_raw(), 0))
      .map_err(std::io::Error::from)
  }
}

#[must_use]
pub fn unix_listener_definitely_closed(path: &Path) -> bool {
  #[cfg(not(target_os = "linux"))]
  {
    let _ = path;
    false
  }
  #[cfg(target_os = "linux")]
  {
    let Ok(effective) = UnixSocketAddress::new(path) else {
      return false;
    };
    let Ok(address) = socket2::SockAddr::unix(effective.effective()) else {
      return false;
    };
    let Ok(socket) = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None)
    else {
      return false;
    };
    if socket.set_nonblocking(true).is_err() {
      return false;
    }
    matches!(
        socket.connect(&address),
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused
    )
  }
}

pub trait BlockingTransportStream:
  std::fmt::Debug + std::io::Read + std::io::Write + Send + Sync
{
  /// # Errors
  fn try_clone_box(&self) -> std::io::Result<Box<dyn BlockingTransportStream>>;
  /// # Errors
  fn set_read_timeout(&self, timeout: std::time::Duration) -> std::io::Result<()>;
}

impl BlockingTransportStream for std::os::unix::net::UnixStream {
  fn try_clone_box(&self) -> std::io::Result<Box<dyn BlockingTransportStream>> {
    Ok(Box::new(self.try_clone()?))
  }

  fn set_read_timeout(&self, timeout: std::time::Duration) -> std::io::Result<()> {
    std::os::unix::net::UnixStream::set_read_timeout(self, Some(timeout))
  }
}

/// # Errors
pub fn connect_blocking(
  path: &Path,
  rules: PeerRules,
) -> std::io::Result<Box<dyn BlockingTransportStream>> {
  let endpoint = endpoint_behind(path);
  let path = endpoint.as_ref();
  let (stream, is_abstract) = connect_std_reached(path)?;
  let (uid, pid) = std_peer_credentials(&stream)?;
  check_listener_blocking(path, rules, is_abstract, uid, pid)?;
  Ok(Box::new(stream))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn never_accepts(_: u32, _: u32) -> PeerVerdict {
    PeerVerdict::Drop
  }

  fn same_uid(peer: u32, own: u32) -> PeerVerdict {
    if peer == own {
      PeerVerdict::Accept
    } else {
      PeerVerdict::Drop
    }
  }

  fn recorded_own(peer: u32, own: u32, pid: u32, recorded: u32) -> ServerVerdict {
    if peer != own {
      ServerVerdict::OtherUid
    } else if recorded == 0 {
      ServerVerdict::NoRecord
    } else if pid == recorded {
      ServerVerdict::Served
    } else {
      ServerVerdict::OtherPid
    }
  }

  fn never_served(_: u32, _: u32, _: u32, _: u32) -> ServerVerdict {
    ServerVerdict::OtherUid
  }

  const OWN: PeerRules = PeerRules {
    peer: same_uid,
    server: recorded_own,
  };

  const NONE: PeerRules = PeerRules {
    peer: never_accepts,
    server: never_served,
  };

  fn dir_of_exact_len(tag: &str, target: usize) -> PathBuf {
    let tag = format!("pa-transport-sun-path-{tag}-{}", std::process::id());
    let base = std::env::temp_dir().join(&tag);
    let base = if base.as_os_str().len() + 21 <= target {
      base
    } else {
      Path::new("/tmp").join(&tag)
    };
    let mut dir = base;
    while dir.as_os_str().len() + 22 < target {
      dir = dir.join("d".repeat(20));
    }
    let pad = target
      .checked_sub(dir.as_os_str().len() + 1)
      .expect("base must leave room for a file name");
    dir = dir.join("d".repeat(pad));
    assert_eq!(dir.as_os_str().len(), target);
    std::fs::create_dir_all(&dir).expect("create deep dir");
    dir
  }

  #[tokio::test]
  async fn an_endpoint_binds_by_its_path_and_both_connects_reach_it() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("daemon.sock");
    let listener = bind_transport(&socket, same_uid).await.expect("bind");
    assert_eq!(
      super::super::endpoints::is_socket_file(&socket),
      ENDPOINTS_ARE_FILES
    );
    assert!(bind_transport(&socket, never_accepts).await.is_err());
    let client = connect_transport(&socket, OWN).await.expect("connect");
    let server = listener.accept().await.expect("accept");
    let (_reader, mut writer) = server.split();
    writer.write_all(b"ping").await.expect("write");
    let (mut reader, _writer) = client.split();
    let mut buf = [0u8; 4];
    reader.read_exact(&mut buf).await.expect("read");
    assert_eq!(&buf, b"ping");
    let blocking = connect_blocking(&socket, OWN);
    assert!(blocking.is_ok(), "{blocking:?}");
    let _ = std::fs::remove_file(&socket);
  }

  #[tokio::test]
  async fn a_client_refuses_a_listener_the_rule_drops() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("daemon.sock");
    let _listener = bind_tokio(&socket).expect("bind");
    let error = connect_transport(&socket, NONE)
      .await
      .err()
      .expect("refused");
    assert!(error.to_string().contains("not by this user"), "{error}");
    let error = connect_blocking(&socket, NONE).expect_err("refused");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    let _ = std::fs::remove_file(&socket);
  }

  #[tokio::test]
  async fn a_socket_file_is_reached_when_no_abstract_socket_listens() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("legacy.sock");
    let _listener = tokio::net::UnixListener::bind(&socket).expect("bind a file");
    assert!(connect_transport(&socket, OWN).await.is_ok());
    assert!(connect_blocking(&socket, OWN).is_ok());
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn an_abstract_listener_is_accepted_only_as_the_recorded_process() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("daemon.sock");
    let record = record_path(&socket);
    assert_eq!(record, dir.path().join("daemon.sock.pid"));
    let listener = bind_transport(&socket, same_uid).await.expect("bind");
    assert_eq!(read_record(&record), std::process::id());
    assert!(connect_transport(&socket, OWN).await.is_ok());
    drop(listener);
    assert!(!record.exists());

    let _squatter =
      tokio::net::UnixListener::bind(abstract_address(&socket).expect("name")).expect("bind");
    let error = connect_transport(&socket, OWN)
      .await
      .err()
      .expect("refused");
    assert!(
      error.to_string().contains("no Eukhe process is recorded"),
      "{error}"
    );
    let error = connect_blocking(&socket, OWN).expect_err("refused");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    std::fs::write(&record, format!("{}\n", std::process::id() + 1)).expect("record");
    let error = connect_transport(&socket, OWN)
      .await
      .err()
      .expect("refused");
    assert!(
      error
        .to_string()
        .contains("not by the Eukhe process recorded"),
      "{error}"
    );
    std::fs::write(&record, format!("{}\n", std::process::id())).expect("record");
    assert!(connect_transport(&socket, OWN).await.is_ok());
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn a_client_waits_for_the_record_of_a_listener_that_just_bound() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("daemon.sock");
    let _listener =
      tokio::net::UnixListener::bind(abstract_address(&socket).expect("name")).expect("bind");
    let late = socket.clone();
    let recorder = tokio::spawn(async move {
      tokio::time::sleep(Duration::from_millis(100)).await;
      write_record(&late).expect("record");
    });
    assert!(connect_transport(&socket, OWN).await.is_ok());
    recorder.await.expect("recorder");
  }

  #[cfg(target_os = "linux")]
  #[tokio::test]
  async fn a_deep_socket_file_is_reached_through_its_dir() {
    let dir = dir_of_exact_len("deep", 120);
    let socket = dir.join("daemon.sock");
    let _ = std::fs::remove_file(&socket);
    assert!(socket.as_os_str().len() > MAX_SUN_PATH);
    let address = UnixSocketAddress::new(&socket).expect("re-anchor");
    let _listener = tokio::net::UnixListener::bind(address.effective()).expect("bind");
    assert!(super::super::endpoints::is_socket_file(&socket));
    assert!(connect_transport(&socket, OWN).await.is_ok());
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[tokio::test]
  async fn an_endpoint_path_past_the_limit_errors_clearly() {
    let dir = dir_of_exact_len("toolong", 120);
    let socket = dir.join("n".repeat(120));
    let error = bind_transport(&socket, never_accepts)
      .await
      .err()
      .expect("no address names it");
    assert!(error.to_string().contains("exceeds"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
  }
}
