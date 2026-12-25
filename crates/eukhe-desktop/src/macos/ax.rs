use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use super::ffi::ax::{AxCode, AxHandle, Names, Read, Value, Width};
use super::ffi::sky::Spi;
use crate::ax::{
  Availability, AxProps, Completeness, Identity, Role, Selection, Unread, WalkBounds,
};
use crate::error::{Error, Permission, Refusal, Unverified};
use crate::geometry::ElementBounds;
use crate::types::{Focus, Window};

pub(super) const AX_TIMEOUT_SECONDS: f32 = 2.0;

const NODE_ATTRIBUTES: [&str; 18] = [
  "AXChildren",
  "AXRole",
  "AXTitle",
  "AXValue",
  "AXDescription",
  "AXEnabled",
  "AXFocused",
  "AXSelected",
  "AXSubrole",
  "AXRoleDescription",
  "AXValueDescription",
  "AXHelp",
  "AXIdentifier",
  "AXURL",
  "AXPlaceholderValue",
  "AXTitleUIElement",
  "AXPosition",
  "AXSize",
];
const CHILDREN: usize = 0;
const ROLE: usize = 1;
const TITLE: usize = 2;
const VALUE: usize = 3;
const DESCRIPTION: usize = 4;
const ENABLED: usize = 5;
const FOCUSED: usize = 6;
const SELECTED: usize = 7;
const SUBROLE: usize = 8;
const ROLE_DESCRIPTION: usize = 9;
const VALUE_DESCRIPTION: usize = 10;
const HELP: usize = 11;
const IDENTIFIER: usize = 12;
const URL: usize = 13;
const PLACEHOLDER: usize = 14;
const TITLE_ELEMENT: usize = 15;
const POSITION: usize = 16;
const SIZE: usize = 17;

const IDENTIFYING: [usize; 11] = [
  SUBROLE,
  ROLE_DESCRIPTION,
  TITLE,
  DESCRIPTION,
  VALUE,
  VALUE_DESCRIPTION,
  HELP,
  IDENTIFIER,
  URL,
  PLACEHOLDER,
  TITLE_ELEMENT,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum NodeRead {
  Walk,
  WalkWithBounds,
  Props,
}

impl NodeRead {
  const ALL: [Self; 3] = [Self::Walk, Self::WalkWithBounds, Self::Props];

  const fn attributes(self) -> Range<usize> {
    match self {
      Self::Walk => CHILDREN..POSITION,
      Self::WalkWithBounds => CHILDREN..NODE_ATTRIBUTES.len(),
      Self::Props => ROLE..NODE_ATTRIBUTES.len(),
    }
  }

  pub(super) const fn of(bounds: WalkBounds) -> Self {
    match bounds {
      WalkBounds::Read => Self::WalkWithBounds,
      WalkBounds::Skip => Self::Walk,
    }
  }
}

pub(super) struct Requests {
  names: [Names; NodeRead::ALL.len()],
}

impl Requests {
  pub(super) fn new() -> Self {
    Self {
      names: NodeRead::ALL.map(|read| Names::new(&NODE_ATTRIBUTES[read.attributes()])),
    }
  }

  fn names(&self, read: NodeRead) -> &Names {
    &self.names[read as usize]
  }
}

pub(super) struct NodeValues {
  values: Vec<Read>,
  first: usize,
}

impl NodeValues {
  pub(super) fn read(element: &AxHandle, requests: &Requests, read: NodeRead) -> Self {
    Self {
      values: element.read_many(requests.names(read)),
      first: read.attributes().start,
    }
  }

  fn offset(&self, index: usize) -> Option<usize> {
    index
      .checked_sub(self.first)
      .filter(|&offset| offset < self.values.len())
  }

  fn get(&self, index: usize) -> &Read {
    const UNREAD: Read = Err(AxCode::Failure);
    self
      .offset(index)
      .map_or(&UNREAD, |offset| &self.values[offset])
  }

  fn text(&self, index: usize) -> Option<&str> {
    let Ok(Some(Value::Text(text))) = self.get(index) else {
      return None;
    };
    Some(text)
  }

  fn flag(&self, index: usize, default: bool) -> bool {
    if let Ok(Some(Value::Bool(flag))) = self.get(index) {
      return *flag;
    }
    if let Ok(Some(Value::Int(number))) = self.get(index) {
      return *number != 0;
    }
    default
  }

  pub(super) fn take_children(&mut self) -> (Vec<AxHandle>, Answer) {
    let Some(offset) = self.offset(CHILDREN) else {
      return (Vec::new(), Answer::Unanswered);
    };
    let slot = &mut self.values[offset];
    let answer = answered(slot);
    let Ok(Some(Value::Elements(children))) = std::mem::replace(slot, Ok(None)) else {
      return (Vec::new(), answer);
    };
    (children, answer)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
  Answered,
  Unanswered,
}

fn answered(read: &Read) -> Answer {
  match read {
    Ok(_) | Err(AxCode::NoValue | AxCode::AttributeUnsupported) => Answer::Answered,
    Err(_) => Answer::Unanswered,
  }
}

pub(super) fn refused(code: AxCode, what: &str) -> Error {
  match code {
    AxCode::InvalidElement => Error::Refused(Refusal::Vanished),
    AxCode::ApiDisabled => Error::Refused(Refusal::NotPermitted {
      permission: Permission::Accessibility,
    }),
    AxCode::CannotComplete => Error::Refused(Refusal::Ax {
      detail: format!("{what}: the app did not answer in time").into(),
    }),
    AxCode::Failure
    | AxCode::IllegalArgument
    | AxCode::AttributeUnsupported
    | AxCode::ActionUnsupported
    | AxCode::NotImplemented
    | AxCode::NoValue
    | AxCode::Other(_) => Error::Refused(Refusal::Ax {
      detail: format!("{what} ({code:?})").into(),
    }),
  }
}

pub(super) fn after_send(code: AxCode, what: &str) -> Error {
  if code == AxCode::CannotComplete {
    Error::Unverified(Unverified::AxUnconfirmed {
      detail: format!(
        "{what}: the app did not answer in time, so it may already have taken effect"
      )
      .into(),
    })
  } else {
    refused(code, what)
  }
}

pub(super) fn props(
  values: &NodeValues,
  child_count: u32,
  bounds: WalkBounds,
  actions: Vec<String>,
  linked: impl FnOnce(&AxHandle) -> Result<Option<String>, AxCode>,
) -> Result<AxProps, Error> {
  let native_role = role_from(values.get(ROLE))?;
  let own_title = nonempty(values.text(TITLE));
  let own_description = nonempty(values.text(DESCRIPTION));
  let has_own_label = own_title.is_some() || own_description.is_some();
  let (placeholder, linked_label) = if has_own_label {
    (None, Ok(None))
  } else {
    (
      nonempty(values.text(PLACEHOLDER)),
      match values.get(TITLE_ELEMENT) {
        Ok(Some(Value::Element(label))) => linked(label),
        Ok(_) | Err(AxCode::Failure | AxCode::NoValue | AxCode::AttributeUnsupported) => Ok(None),
        Err(code) => Err(*code),
      },
    )
  };
  let value = values.get(VALUE).as_ref().ok().and_then(|value| {
    value
      .as_ref()
      .and_then(|value| nonempty_owned(stringify(value)))
  });
  let linked_answered = linked_label.is_ok();
  let (title, description) = if let Ok(Some(label)) = linked_label {
    (Some(label), None)
  } else {
    (own_title, own_description.or(placeholder))
  };
  let label_read = label_complete(values, &native_role, title.is_some(), has_own_label);
  let role_name = window_control_name(
    &native_role,
    title.is_some() || description.is_some(),
    values.text(SUBROLE),
  );
  let identity = if linked_answered {
    identity(values, &native_role, [&title, &value, &description])
  } else {
    None
  };
  let fields = identity
    .as_ref()
    .map_or(Completeness::Partial, |_| Completeness::Whole);
  Ok(AxProps {
    role: Role::from_macos(&native_role),
    availability: if values.flag(ENABLED, true) {
      Availability::Enabled
    } else {
      Availability::Disabled
    },
    focus: if values.flag(FOCUSED, false) {
      Focus::Focused
    } else {
      Focus::Unfocused
    },
    selection: selection(values, &native_role),
    bounds: match bounds {
      WalkBounds::Read => element_bounds(values.get(POSITION), values.get(SIZE)),
      WalkBounds::Skip => None,
    },
    native_role,
    title,
    value,
    description,
    role_name: role_name.map(str::to_owned),
    actions,
    child_count,
    identity: identity.map(Identity),
    fields,
    label_read,
    unread_children: Unread::Count(0),
  })
}

fn role_from(read: &Read) -> Result<String, Error> {
  match read {
    Ok(Some(Value::Text(role))) => Ok(role.clone()),
    Ok(_) => Err(Error::Refused(Refusal::Ax {
      detail: "the element has no role".into(),
    })),
    Err(code) => Err(refused(*code, "reading the element's role")),
  }
}

fn nonempty(text: Option<&str>) -> Option<String> {
  text.filter(|text| !text.is_empty()).map(str::to_owned)
}

fn nonempty_owned(text: Option<String>) -> Option<String> {
  text.filter(|text| !text.is_empty())
}

fn is_button(native_role: &str) -> bool {
  native_role == "AXButton"
}

fn label_complete(
  values: &NodeValues,
  native_role: &str,
  titled: bool,
  has_own_label: bool,
) -> Completeness {
  let answers = |index| label_answered(values.get(index));
  let complete = answers(TITLE)
    && (titled
      || (answers(DESCRIPTION)
        && (has_own_label || answers(PLACEHOLDER))
        && (!is_button(native_role) || answers(SUBROLE))));
  if complete {
    Completeness::Whole
  } else {
    Completeness::Partial
  }
}

fn label_answered(read: &Read) -> bool {
  matches!(
    read,
    Ok(None | Some(Value::Text(_))) | Err(AxCode::NoValue | AxCode::AttributeUnsupported)
  )
}

fn window_control_name(
  native_role: &str,
  labelled: bool,
  subrole: Option<&str>,
) -> Option<&'static str> {
  if labelled || !is_button(native_role) {
    return None;
  }
  const SUBROLES: [(&str, &str); 4] = [
    ("AXCloseButton", "close"),
    ("AXMinimizeButton", "minimize"),
    ("AXZoomButton", "zoom"),
    ("AXFullScreenButton", "full screen"),
  ];
  subrole.and_then(|subrole| {
    SUBROLES
      .iter()
      .find_map(|&(name, label)| (subrole == name).then_some(label))
  })
}

fn selection(values: &NodeValues, native_role: &str) -> Selection {
  let selectable = matches!(native_role, "AXRow" | "AXCell" | "AXButton" | "AXImage");
  if selectable && values.flag(SELECTED, false) {
    Selection::Selected
  } else {
    Selection::Unselected
  }
}

fn identity(
  values: &NodeValues,
  native_role: &str,
  [title, value, description]: [&Option<String>; 3],
) -> Option<u64> {
  let mut hasher = DefaultHasher::new();
  native_role.hash(&mut hasher);
  for index in IDENTIFYING {
    let read = values.get(index);
    if let Err(AxCode::Failure) = read {
      hasher.write_u8(0);
      continue;
    }
    if answered(read) == Answer::Unanswered {
      return None;
    }
    hasher.write_u8(1);
    match index {
      TITLE => title.hash(&mut hasher),
      VALUE => value.hash(&mut hasher),
      DESCRIPTION => description.hash(&mut hasher),
      URL => {
        let Ok(Some(Value::Url(url))) = read else {
          None::<&str>.hash(&mut hasher);
          continue;
        };
        Some(url.as_str()).hash(&mut hasher);
      }
      _ => read_text(read).hash(&mut hasher),
    }
  }
  Some(hasher.finish())
}

fn read_text(read: &Read) -> Option<&str> {
  let Ok(Some(Value::Text(text))) = read else {
    return None;
  };
  (!text.is_empty()).then_some(text.as_str())
}

pub(super) fn stringify(value: &Value) -> Option<String> {
  match value {
    Value::Text(text) | Value::Url(text) => Some(text.clone()),
    Value::Bool(flag) => Some(flag.to_string()),
    Value::Int(number) => Some(number.to_string()),
    #[allow(
      clippy::cast_possible_truncation,
      reason = "a single-width float prints at the precision it was stored with"
    )]
    Value::Float(number, Width::Single) => Some((*number as f32).to_string()),
    Value::Float(number, Width::Double) => Some(number.to_string()),
    Value::Element(element) => [element.read("AXTitle"), element.read("AXDescription")]
      .iter()
      .find_map(read_text)
      .map(str::to_owned),
    Value::Elements(_)
    | Value::Point { .. }
    | Value::Size { .. }
    | Value::Range { .. }
    | Value::Other => None,
  }
}

fn element_bounds(position: &Read, size: &Read) -> Option<ElementBounds> {
  let (Ok(Some(Value::Point { x, y })), Ok(Some(Value::Size { width, height }))) = (position, size)
  else {
    return None;
  };
  Some(ElementBounds {
    x: *x,
    y: *y,
    width: *width,
    height: *height,
  })
}

pub(super) fn linked_label(label: &AxHandle) -> Result<Option<String>, AxCode> {
  for attribute in ["AXValue", "AXTitle"] {
    match label.read(attribute) {
      Ok(Some(Value::Text(text))) if !text.is_empty() => return Ok(Some(text)),
      Ok(_) | Err(AxCode::NoValue | AxCode::AttributeUnsupported | AxCode::Failure) => {}
      Err(code) => return Err(code),
    }
  }
  Ok(None)
}

pub(super) fn application(pid: i32) -> AxHandle {
  let app = AxHandle::application(pid);
  app.set_timeout(AX_TIMEOUT_SECONDS);
  app
}

pub(super) fn element(read: Read) -> Option<AxHandle> {
  let Ok(Some(Value::Element(element))) = read else {
    return None;
  };
  Some(element)
}

pub(super) fn window_element(spi: &Spi, pid: i32, window: &Window) -> Result<AxHandle, Error> {
  let app = application(pid);
  let windows = match app.read("AXWindows") {
    Ok(Some(Value::Elements(windows))) => windows,
    Ok(_) => Vec::new(),
    Err(code) => return Err(refused(code, "listing the app's windows")),
  };
  let id = super::windows::server_id(window);
  if let (Some(get), Some(id)) = (spi.window_id_fn(), id) {
    if let Some(found) = windows
      .iter()
      .find(|element| element.window_id(get) == Some(id))
    {
      return Ok(found.clone());
    }
  }
  windows
    .into_iter()
    .find(|element| frames_match(element, window))
    .ok_or_else(|| {
      Error::Refused(Refusal::Ax {
        detail: format!(
          "window {} is not among {}'s accessibility windows",
          window.id, window.app
        )
        .into(),
      })
    })
}

fn frames_match(element: &AxHandle, window: &Window) -> bool {
  let close = |a: f64, b: f64| (a - b).abs() <= 2.0;
  let bounds = element_bounds(&element.read("AXPosition"), &element.read("AXSize"));
  let title = read_text(&element.read("AXTitle"))
    .unwrap_or_default()
    .to_owned();
  bounds.is_some_and(|bounds| {
    [
      (bounds.x, f64::from(window.bounds.x)),
      (bounds.y, f64::from(window.bounds.y)),
      (bounds.width, f64::from(window.bounds.width)),
      (bounds.height, f64::from(window.bounds.height)),
    ]
    .into_iter()
    .all(|(a, b)| close(a, b))
  }) && (window.title.is_empty() || title == window.title)
}

fn window_id_of(spi: &Spi, read: impl FnOnce() -> Read) -> Option<u32> {
  let get = spi.window_id_fn()?;
  element(read())?.window_id(get)
}

pub(super) fn focused_window_id(spi: &Spi, pid: i32) -> Option<u32> {
  window_id_of(spi, || application(pid).read("AXFocusedWindow"))
}

pub(super) fn focused_element(pid: i32) -> Option<AxHandle> {
  element(application(pid).read("AXFocusedUIElement"))
}

pub(super) fn element_window_id(spi: &Spi, element: &AxHandle) -> Option<u32> {
  window_id_of(spi, || element.read("AXWindow"))
}

pub(super) fn native_role(element: &AxHandle) -> Result<String, Error> {
  role_from(&element.read("AXRole"))
}

pub(super) fn reports_active(pid: i32) -> Option<bool> {
  let Ok(Some(Value::Bool(active))) = application(pid).read("AXFrontmost") else {
    return None;
  };
  Some(active)
}

#[cfg(test)]
#[path = "ax_tests.rs"]
mod tests;
