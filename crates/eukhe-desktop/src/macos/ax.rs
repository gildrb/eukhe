//! Element reads for the tree walk and the element steps: one batched read
//! per element, labels, identity, and where focus is (port of omp
//! `crates/natives/src/desktop/macos/ax.rs`).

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

/// How long an app may take to answer one request.
pub(super) const AX_TIMEOUT_SECONDS: f32 = 2.0;

/// The attributes one element read asks for, in one round trip. Ordered so
/// each read is a contiguous range: a walk without bounds drops the last
/// two, `props` drops `AXChildren`, whose count it reads without the array.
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

/// The attributes that, with the role, tell an element apart in its window.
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

/// Which slice of [`NODE_ATTRIBUTES`] one read requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum NodeRead {
    Walk,
    WalkWithBounds,
    Props,
}

impl NodeRead {
    /// Every read, in discriminant order, so a [`Requests`] array indexes
    /// directly by `read as usize`.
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

/// Each [`NodeRead`]'s names as the array it sends, built once per backend.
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

/// One element's values from a batched read.
pub(super) struct NodeValues {
    values: Vec<Read>,
    /// [`NODE_ATTRIBUTES`] index of the first value.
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
        self.offset(index)
            .map_or(&UNREAD, |offset| &self.values[offset])
    }

    fn text(&self, index: usize) -> Option<&str> {
        match self.get(index) {
            Ok(Some(Value::Text(text))) => Some(text),
            Ok(_) | Err(_) => None,
        }
    }

    fn flag(&self, index: usize, default: bool) -> bool {
        match self.get(index) {
            Ok(Some(Value::Bool(flag))) => *flag,
            Ok(Some(Value::Int(number))) => *number != 0,
            Ok(_) | Err(_) => default,
        }
    }

    /// The children a walk read, and whether the app answered for them.
    pub(super) fn take_children(&mut self) -> (Vec<AxHandle>, Answer) {
        let Some(offset) = self.offset(CHILDREN) else {
            return (Vec::new(), Answer::Unanswered);
        };
        let slot = &mut self.values[offset];
        let answer = answered(slot);
        match std::mem::replace(slot, Ok(None)) {
            Ok(Some(Value::Elements(children))) => (children, answer),
            Ok(_) | Err(_) => (Vec::new(), answer),
        }
    }
}

/// Whether a read got the element's answer: a value, or its saying it has
/// none.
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

/// An AX failure before anything was sent.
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

/// An AX failure of a write or action: one the app did not answer in time
/// may still apply.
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

/// Builds one element's props from its batched values; `linked` reads the
/// label of an `AXTitleUIElement`.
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
                Ok(_) | Err(AxCode::Failure | AxCode::NoValue | AxCode::AttributeUnsupported) => {
                    Ok(None)
                }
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
    let (title, description) = match linked_label {
        Ok(Some(label)) => (Some(label), None),
        Ok(None) | Err(_) => (own_title, own_description.or(placeholder)),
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
    let fields = match identity {
        Some(_) => Completeness::Whole,
        None => Completeness::Partial,
    };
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

/// Reads a role out of an element's role attribute.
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

/// Whether the role is a button.
fn is_button(native_role: &str) -> bool {
    native_role == "AXButton"
}

/// Whether the role and every field the label is chosen from answered.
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

/// An absent string is an answer; an error or a value of another type is
/// not.
fn label_answered(read: &Read) -> bool {
    match read {
        Ok(None | Some(Value::Text(_))) | Err(AxCode::NoValue | AxCode::AttributeUnsupported) => {
            true
        }
        Ok(Some(_)) | Err(_) => false,
    }
}

/// The name a window's own unlabelled button takes from its subrole.
fn window_control_name(
    native_role: &str,
    labelled: bool,
    subrole: Option<&str>,
) -> Option<&'static str> {
    if labelled || !is_button(native_role) {
        return None;
    }
    match subrole? {
        "AXCloseButton" => Some("close"),
        "AXMinimizeButton" => Some("minimize"),
        "AXZoomButton" => Some("zoom"),
        "AXFullScreenButton" => Some("full screen"),
        _ => None,
    }
}

/// Rows, cells, buttons and file icons report selection; Finder's icon
/// list reports a section, not its icons, as selected.
fn selection(values: &NodeValues, native_role: &str) -> Selection {
    let selectable = matches!(native_role, "AXRow" | "AXCell" | "AXButton" | "AXImage");
    if selectable && values.flag(SELECTED, false) {
        Selection::Selected
    } else {
        Selection::Unselected
    }
}

/// The element's identity, hashed from its role and identifying
/// attributes; `None` when the app did not answer one of them. A read that
/// fails outright counts as its own value: `AppKit` fails some on every read.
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
            URL => match read {
                Ok(Some(Value::Url(url))) => Some(url.as_str()),
                Ok(_) | Err(_) => None,
            }
            .hash(&mut hasher),
            _ => match read {
                Ok(Some(Value::Text(text))) if !text.is_empty() => Some(text.as_str()),
                Ok(_) | Err(_) => None,
            }
            .hash(&mut hasher),
        }
    }
    Some(hasher.finish())
}

/// The non-empty text of a read, ignoring errors and other types.
fn read_text(read: &Read) -> Option<&str> {
    match read {
        Ok(Some(Value::Text(text))) if !text.is_empty() => Some(text.as_str()),
        Ok(_) | Err(_) => None,
    }
}

/// A value as stable text: numbers as numbers, an element (a radio
/// group's selected button) as its title; `None` for structured values.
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
    match (position, size) {
        (Ok(Some(Value::Point { x, y })), Ok(Some(Value::Size { width, height }))) => {
            Some(ElementBounds {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            })
        }
        (Ok(_) | Err(_), Ok(_) | Err(_)) => None,
    }
}

/// The label of a linked title element: its value, as static text holds
/// it, else its title.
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

/// The application element of `pid`, with the session's request timeout.
pub(super) fn application(pid: i32) -> AxHandle {
    let app = AxHandle::application(pid);
    app.set_timeout(AX_TIMEOUT_SECONDS);
    app
}

pub(super) fn element(read: Read) -> Option<AxHandle> {
    match read {
        Ok(Some(Value::Element(element))) => Some(element),
        Ok(_) | Err(_) => None,
    }
}

/// The window element of `window` in its app: the one with its window
/// server id, else the one with its frame and title.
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
            (bounds.x, window.bounds.x),
            (bounds.y, window.bounds.y),
            (bounds.width, window.bounds.width),
            (bounds.height, window.bounds.height),
        ]
        .into_iter()
        .all(|(a, b)| close(a, f64::from(b)))
    }) && (window.title.is_empty() || title == window.title)
}

/// The window server id of the window `read` names, once the window id
/// function is available.
fn window_id_of(spi: &Spi, read: impl FnOnce() -> Read) -> Option<u32> {
    let get = spi.window_id_fn()?;
    element(read())?.window_id(get)
}

/// The window server id of the window `pid` reports focused.
pub(super) fn focused_window_id(spi: &Spi, pid: i32) -> Option<u32> {
    window_id_of(spi, || application(pid).read("AXFocusedWindow"))
}

/// The element holding keyboard focus in `pid`.
pub(super) fn focused_element(pid: i32) -> Option<AxHandle> {
    element(application(pid).read("AXFocusedUIElement"))
}

/// The window server id of the window `element` sits in.
pub(super) fn element_window_id(spi: &Spi, element: &AxHandle) -> Option<u32> {
    window_id_of(spi, || element.read("AXWindow"))
}

/// The element's role as its app names it.
pub(super) fn native_role(element: &AxHandle) -> Result<String, Error> {
    role_from(&element.read("AXRole"))
}

/// Whether the app reports itself active.
pub(super) fn reports_active(pid: i32) -> Option<bool> {
    match application(pid).read("AXFrontmost") {
        Ok(Some(Value::Bool(active))) => Some(active),
        Ok(_) | Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(entries: &[(usize, Read)], read: NodeRead) -> NodeValues {
        let range = read.attributes();
        let mut values: Vec<Read> = vec![Err(AxCode::NoValue); range.len()];
        for (index, value) in entries {
            values[index - range.start] = value.clone();
        }
        NodeValues {
            values,
            first: range.start,
        }
    }

    #[allow(clippy::unnecessary_wraps, reason = "a read as the batch gives it")]
    fn text(text: &str) -> Read {
        Ok(Some(Value::Text(text.to_owned())))
    }

    fn read(entries: &[(usize, Read)]) -> Result<AxProps, Error> {
        props(
            &values(entries, NodeRead::Props),
            0,
            WalkBounds::Read,
            Vec::new(),
            |_| Ok(None),
        )
    }

    #[test]
    fn a_button_reads_its_title_value_state_and_bounds() {
        let props = read(&[
            (ROLE, text("AXButton")),
            (TITLE, text("Press me")),
            (ENABLED, Ok(Some(Value::Bool(false)))),
            (POSITION, Ok(Some(Value::Point { x: 10.0, y: 20.0 }))),
            (
                SIZE,
                Ok(Some(Value::Size {
                    width: 80.0,
                    height: 24.0,
                })),
            ),
        ])
        .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(props.role, Role::Button);
        assert_eq!(props.title.as_deref(), Some("Press me"));
        assert_eq!(props.availability, Availability::Disabled);
        assert_eq!(props.bounds.map(|bounds| bounds.center().x), Some(50.0));
        assert_eq!(props.label_read, Completeness::Whole);
        assert_eq!(props.fields, Completeness::Whole);
    }

    #[test]
    fn an_unlabelled_window_button_takes_its_subrole_name() {
        let props = read(&[(ROLE, text("AXButton")), (SUBROLE, text("AXCloseButton"))])
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(props.label(), Some("close"));
    }

    #[test]
    fn a_field_without_a_label_uses_its_placeholder() {
        let props = read(&[(ROLE, text("AXTextField")), (PLACEHOLDER, text("Name"))])
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(props.label(), Some("Name"));
    }

    #[test]
    fn an_unanswered_identifying_field_leaves_no_identity() {
        let props = read(&[
            (ROLE, text("AXButton")),
            (HELP, Err(AxCode::CannotComplete)),
        ])
        .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(props.identity, None);
        assert_eq!(props.fields, Completeness::Partial);
        // AppKit fails some attributes on every read: that is an answer.
        let props = read(&[(ROLE, text("AXButton")), (HELP, Err(AxCode::Failure))])
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(props.identity.is_some());
    }

    #[test]
    fn a_gone_element_is_vanished_and_an_untrusted_process_is_refused() {
        assert_eq!(
            read(&[(ROLE, Err(AxCode::InvalidElement))]).err(),
            Some(Error::Refused(Refusal::Vanished))
        );
        assert_eq!(
            read(&[(ROLE, Err(AxCode::ApiDisabled))]).err(),
            Some(Error::Refused(Refusal::NotPermitted {
                permission: Permission::Accessibility
            }))
        );
    }

    #[test]
    fn numbers_print_at_their_stored_precision() {
        assert_eq!(
            stringify(&Value::Float(f64::from(0.185f32), Width::Single)).as_deref(),
            Some("0.185")
        );
        assert_eq!(stringify(&Value::Int(1)).as_deref(), Some("1"));
        assert_eq!(
            stringify(&Value::Range {
                location: 0,
                length: 1
            }),
            None
        );
    }

    #[test]
    fn a_write_the_app_did_not_answer_may_have_landed() {
        assert!(matches!(
            after_send(AxCode::CannotComplete, "pressing"),
            Error::Unverified(Unverified::AxUnconfirmed { .. })
        ));
        assert!(matches!(
            after_send(AxCode::ActionUnsupported, "pressing"),
            Error::Refused(Refusal::Ax { .. })
        ));
    }
}
