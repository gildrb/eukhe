use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nix::errno::Errno;
use nix::libc::timespec;
use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};
use tokio::io::{unix::AsyncFd, Interest};
use tokio::task::JoinHandle;

use super::{HandleId, Listener, Notice, Sink};

const O_EVTONLY: i32 = 0x0000_8000;

const EVENT_BATCH: usize = 64;

const NO_WAIT: timespec = timespec {
  tv_sec: 0,
  tv_nsec: 0,
};

fn vnode_flags() -> FilterFlag {
  FilterFlag::NOTE_DELETE
    | FilterFlag::NOTE_WRITE
    | FilterFlag::NOTE_EXTEND
    | FilterFlag::NOTE_ATTRIB
    | FilterFlag::NOTE_LINK
    | FilterFlag::NOTE_RENAME
    | FilterFlag::NOTE_REVOKE
}

struct KqueueFd(Kqueue);

impl AsRawFd for KqueueFd {
  fn as_raw_fd(&self) -> RawFd {
    self.0.as_fd().as_raw_fd()
  }
}

struct Watch {
  handle: HandleId,
  _file: File,
  listener: Listener,
}

#[derive(Default)]
struct Registry {
  watches: HashMap<usize, Watch>,
  next_handle: HandleId,
}

struct Instance {
  fd: AsyncFd<KqueueFd>,
  registry: Mutex<Registry>,
}

impl Instance {
  fn registry(&self) -> MutexGuard<'_, Registry> {
    self.registry.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

pub(super) struct Backend {
  sink: Sink,
  instance: Option<Arc<Instance>>,
  reader: Option<JoinHandle<()>>,
}

impl Backend {
  pub(super) fn new(sink: Sink) -> Self {
    Self {
      sink,
      instance: None,
      reader: None,
    }
  }

  fn instance(&mut self) -> io::Result<Arc<Instance>> {
    if let Some(instance) = &self.instance {
      return Ok(Arc::clone(instance));
    }
    #[allow(deprecated)]
    let fd = AsyncFd::with_interest(KqueueFd(Kqueue::new()?), Interest::READABLE)?;
    let instance = Arc::new(Instance {
      fd,
      registry: Mutex::new(Registry::default()),
    });
    self.reader = Some(tokio::spawn(read_events(
      Arc::clone(&instance),
      Arc::clone(&self.sink),
    )));
    self.instance = Some(Arc::clone(&instance));
    Ok(instance)
  }

  pub(super) fn add(&mut self, path: &str, listener: Listener) -> io::Result<HandleId> {
    let instance = self.instance()?;
    let file = OpenOptions::new()
      .read(true)
      .custom_flags(O_EVTONLY)
      .open(path)?;
    let Ok(ident) = usize::try_from(file.as_raw_fd()) else {
      return Err(::core::convert::Into::into(io::Error::from(Errno::EBADF)));
    };
    let registration = KEvent::new(
      ident,
      EventFilter::EVFILT_VNODE,
      EventFlag::EV_ADD | EventFlag::EV_ENABLE | EventFlag::EV_CLEAR,
      vnode_flags(),
      0,
      0,
    );
    instance
      .fd
      .get_ref()
      .0
      .kevent(&[registration], &mut [], Some(NO_WAIT))?;
    let mut registry = instance.registry();
    registry.next_handle += 1;
    let handle = registry.next_handle;
    registry.watches.insert(
      ident,
      Watch {
        handle,
        _file: file,
        listener,
      },
    );
    Ok(handle)
  }

  pub(super) fn remove(&self, handle: HandleId) {
    let Some(instance) = &self.instance else {
      return;
    };
    instance
      .registry()
      .watches
      .retain(|_, watch| watch.handle != handle);
  }

  pub(super) fn close(&mut self) {
    if let Some(reader) = self.reader.take() {
      reader.abort();
    }
    if let Some(instance) = self.instance.take() {
      instance.registry().watches.clear();
    }
  }
}

impl Drop for Backend {
  fn drop(&mut self) {
    self.close();
  }
}

async fn read_events(instance: Arc<Instance>, sink: Sink) {
  let empty = KEvent::new(
    0,
    EventFilter::EVFILT_VNODE,
    EventFlag::empty(),
    FilterFlag::empty(),
    0,
    0,
  );
  let mut events = vec![empty; EVENT_BATCH];
  loop {
    let Ok(mut ready) = instance.fd.readable().await else {
      sink(vec![Notice::Broken]);
      return;
    };
    let count =
      match ready.try_io(
        |fd| match fd.get_ref().0.kevent(&[], &mut events, Some(NO_WAIT)) {
          Ok(0) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
          Ok(count) => Ok(count),
          Err(errno) => Err(io::Error::from(errno)),
        },
      ) {
        Ok(Ok(count)) => count,
        Err(_would_block) => continue,
        Ok(Err(_error)) => {
          sink(vec![Notice::Broken]);
          return;
        }
      };
    let notices: Vec<Notice> = {
      let registry = instance.registry();
      events[..count]
        .iter()
        .filter_map(|event| registry.watches.get(&event.ident()))
        .map(|watch| Notice::Event {
          listener: watch.listener.clone(),
          filename: None,
        })
        .collect()
    };
    if !notices.is_empty() {
      sink(notices);
    }
  }
}
