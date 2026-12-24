mod worker;

use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};

use crate::applications::{AppQuery, Application, OpenRequest, Opened};
use crate::ax::tree::{FindQuery, FoundNode, Tree, TreeOptions};
use crate::ax::ElementRef;
use crate::backend::{ClickCount, MouseButton};
use crate::control::{CancelSource, Token};
use crate::error::{Effect, Error, Refusal};
use crate::frame::Screenshot;
use crate::geometry::{FramePoint, ScrollDelta};
use crate::keys::{Chord, Modifiers};
use crate::menus::{MenuItem, MenuPath};
use crate::roster::RosterWindow;
use crate::text_range::TextSelectRequest;
use crate::types::{Capabilities, ImageCaps, Takeover, Window, WindowFilter, WindowSelector};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionOptions {
  pub input_lock: PathBuf,
  pub holder: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObserveOptions {
  #[serde(default)]
  pub screenshot: Option<ImageCaps>,
  #[serde(default)]
  pub tree: Option<TreeOptions>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observation {
  pub window: Window,
  pub screenshot: Option<Screenshot>,
  pub tree: Option<Tree>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Option<ElementRef>", into = "Option<ElementRef>")]
pub enum KeyTarget {
  #[default]
  Focused,
  Element(ElementRef),
}

impl From<Option<ElementRef>> for KeyTarget {
  fn from(element: Option<ElementRef>) -> Self {
    element.map_or(Self::Focused, Self::Element)
  }
}

impl From<KeyTarget> for Option<ElementRef> {
  fn from(target: KeyTarget) -> Self {
    match target {
      KeyTarget::Focused => None,
      KeyTarget::Element(element) => Some(element),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PointTarget {
  Element(ElementRef),
  Pixel(FramePoint),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Step {
  Press {
    target: ElementRef,
  },
  SetValue {
    target: ElementRef,
    value: String,
  },
  Type {
    text: String,
    #[serde(default)]
    into: KeyTarget,
  },
  Key {
    chord: Chord,
    #[serde(default)]
    into: KeyTarget,
  },
  Click {
    at: PointTarget,
    #[serde(default)]
    button: MouseButton,
    #[serde(default)]
    count: ClickCount,
    #[serde(default)]
    modifiers: Modifiers,
  },
  Scroll {
    at: PointTarget,
    delta: ScrollDelta,
  },
  Menu {
    path: MenuPath,
  },
  SelectText {
    target: ElementRef,
    #[serde(flatten)]
    request: TextSelectRequest,
  },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActReport {
  pub steps: Vec<Effect>,
}

type Reply<T> = mpsc::SyncSender<T>;

enum Job {
  Capabilities {
    reply: Reply<Capabilities>,
  },
  Windows {
    filter: WindowFilter,
    reply: Reply<Result<Vec<Window>, Error>>,
  },
  Window {
    selector: WindowSelector,
    reply: Reply<Result<Window, Error>>,
  },
  Observe {
    selector: WindowSelector,
    options: ObserveOptions,
    token: Token,
    reply: Reply<Result<Observation, Error>>,
  },
  Find {
    selector: WindowSelector,
    query: FindQuery,
    token: Token,
    reply: Reply<Result<Vec<FoundNode>, Error>>,
  },
  MenuItems {
    selector: WindowSelector,
    path: Vec<String>,
    reply: Reply<Result<Vec<MenuItem>, Error>>,
  },
  Applications {
    query: AppQuery,
    reply: Reply<Result<Vec<Application>, Error>>,
  },
  Roster {
    reply: Reply<Result<Vec<RosterWindow>, Error>>,
  },
  Act {
    selector: WindowSelector,
    steps: Vec<Step>,
    takeover: Takeover,
    token: Token,
    reply: Reply<Result<ActReport, Error>>,
  },
  Open {
    request: OpenRequest,
    token: Token,
    reply: Reply<Result<Opened, Error>>,
  },
}

struct CancelOnDrop(CancelSource);

impl Drop for CancelOnDrop {
  fn drop(&mut self) {
    self.0.cancel();
  }
}

pub struct Desktop {
  jobs: mpsc::Sender<Job>,
  cancel: CancelOnDrop,
  worker: JoinHandle<()>,
}

fn closed<T>(_: T) -> Error {
  Error::Refused(Refusal::Closed)
}

impl Desktop {
  /// # Errors
  pub fn open(options: SessionOptions) -> Result<Self, Error> {
    let cancel = CancelSource::default();
    let (jobs, inbox) = mpsc::channel();
    let (ready, opened) = mpsc::sync_channel(1);
    let stop = cancel.clone();
    let worker = thread::Builder::new()
      .name("eukhe-desktop".to_owned())
      .spawn(move || worker::run(&options, stop, &inbox, &ready))
      .map_err(|error| {
        Error::Refused(Refusal::Platform {
          detail: format!("cannot start the desktop worker: {error}").into(),
        })
      })?;
    opened.recv().map_err(closed)??;
    Ok(Self {
      jobs,
      cancel: CancelOnDrop(cancel),
      worker,
    })
  }

  #[must_use]
  pub fn read(&self) -> Reader<'_> {
    Reader { desktop: self }
  }

  #[must_use]
  pub fn exec(&self, takeover: Takeover) -> Executor<'_> {
    Executor {
      desktop: self,
      takeover,
    }
  }

  pub fn cancel(&self) {
    self.cancel.0.cancel();
  }

  /// # Errors
  pub fn close(self) -> Result<(), Error> {
    let Self {
      jobs,
      cancel,
      worker,
    } = self;
    drop(cancel);
    drop(jobs);
    worker.join().map_err(|_| {
      Error::Refused(Refusal::Platform {
        detail: "the desktop worker panicked".into(),
      })
    })
  }

  fn token(&self) -> Token {
    self.cancel.0.token()
  }

  fn call<T>(&self, job: impl FnOnce(Reply<T>) -> Job) -> Result<T, Error> {
    let (reply, answer) = mpsc::sync_channel(1);
    self.jobs.send(job(reply)).map_err(closed)?;
    answer.recv().map_err(closed)
  }
}

pub struct Reader<'a> {
  desktop: &'a Desktop,
}

impl Reader<'_> {
  /// # Errors
  pub fn capabilities(&self) -> Result<Capabilities, Error> {
    self.desktop.call(|reply| Job::Capabilities { reply })
  }

  /// # Errors
  pub fn windows(&self, filter: WindowFilter) -> Result<Vec<Window>, Error> {
    self.desktop.call(|reply| Job::Windows { filter, reply })?
  }

  /// # Errors
  pub fn window(&self, selector: WindowSelector) -> Result<Window, Error> {
    self.desktop.call(|reply| Job::Window { selector, reply })?
  }

  /// # Errors
  pub fn observe(
    &self,
    selector: WindowSelector,
    options: ObserveOptions,
  ) -> Result<Observation, Error> {
    let token = self.desktop.token();
    self.desktop.call(|reply| Job::Observe {
      selector,
      options,
      token,
      reply,
    })?
  }

  /// # Errors
  pub fn find(&self, selector: WindowSelector, query: FindQuery) -> Result<Vec<FoundNode>, Error> {
    let token = self.desktop.token();
    self.desktop.call(|reply| Job::Find {
      selector,
      query,
      token,
      reply,
    })?
  }

  /// # Errors
  pub fn menu_items(
    &self,
    selector: WindowSelector,
    path: Vec<String>,
  ) -> Result<Vec<MenuItem>, Error> {
    self.desktop.call(|reply| Job::MenuItems {
      selector,
      path,
      reply,
    })?
  }

  /// # Errors
  pub fn applications(&self, query: AppQuery) -> Result<Vec<Application>, Error> {
    self
      .desktop
      .call(|reply| Job::Applications { query, reply })?
  }

  /// # Errors
  pub fn roster(&self) -> Result<Vec<RosterWindow>, Error> {
    self.desktop.call(|reply| Job::Roster { reply })?
  }
}

pub struct Executor<'a> {
  desktop: &'a Desktop,
  takeover: Takeover,
}

impl Executor<'_> {
  /// # Errors
  pub fn act(&self, selector: WindowSelector, steps: Vec<Step>) -> Result<ActReport, Error> {
    let token = self.desktop.token();
    let takeover = self.takeover;
    self.desktop.call(|reply| Job::Act {
      selector,
      steps,
      takeover,
      token,
      reply,
    })?
  }

  /// # Errors
  pub fn open_application(&self, request: OpenRequest) -> Result<Opened, Error> {
    let token = self.desktop.token();
    self.desktop.call(|reply| Job::Open {
      request,
      token,
      reply,
    })?
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::Key;

  #[test]
  fn steps_decode_from_tool_json() {
    let steps: Result<Vec<Step>, _> = serde_json::from_str(
      r#"[
                {"type": "press", "target": "e4"},
                {"type": "key", "chord": "cmd+s"},
                {"type": "type", "text": "hi", "into": "e9"},
                {"type": "click", "at": {"x": 10.5, "y": 4}},
                {"type": "click", "at": "e2", "count": 2},
                {"type": "menu", "path": ["File", "Export…"]},
                {"type": "select_text", "target": "e3", "text": "cat", "prefix": "red "}
            ]"#,
    );
    let steps = steps.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(steps.len(), 7);
    assert_eq!(
      steps[1],
      Step::Key {
        chord: Chord {
          modifiers: Modifiers::NONE.with(crate::keys::Modifier::Meta),
          key: Some(Key::Char('s')),
        },
        into: KeyTarget::Focused,
      }
    );
    assert!(matches!(
      steps[3],
      Step::Click {
        at: PointTarget::Pixel(FramePoint { .. }),
        count: ClickCount::SINGLE,
        ..
      }
    ));
    assert!(serde_json::from_str::<Step>(r#"{"type": "click", "at": "e2", "count": 4}"#).is_err());
    assert!(serde_json::from_str::<Step>(r#"{"type": "menu", "path": []}"#).is_err());
  }
}
