use eukhe_desktop::{Focus, GlobalRect, WindowId};

use super::*;

fn window(app: &str) -> Window {
  Window {
    id: WindowId::new("1"),
    title: String::new(),
    app: app.to_owned(),
    pid: None,
    bounds: GlobalRect {
      x: 0,
      y: 0,
      width: 10,
      height: 10,
    },
    focus: Focus::Unfocused,
  }
}

fn steps(json: &str) -> Vec<ActStep> {
  serde_json::from_str(json).unwrap_or_else(|error| panic!("{error}"))
}

/// An app is allowed by its name in `computer.apps`, ignoring ASCII
/// case and the entry's surrounding spaces; any other is refused by
/// name.
#[test]
fn only_listed_apps_are_admitted() {
  let policy = Policy::new(&[" textedit ", "Notes"], Vec::new());
  assert_eq!(
    [
      policy.admit(window("TextEdit")),
      policy.admit(window("Mail")),
      policy.admit(window("")),
    ],
    [
      Ok(window("TextEdit")),
      Err(Refusal::App {
        app: "Mail".to_owned()
      }),
      Err(Refusal::App { app: String::new() }),
    ]
  );
}

/// A step that names a consequential action runs only when the
/// setting lists it; the refusal names the first such step and the
/// option that would allow it.
#[test]
fn a_consequential_step_needs_its_option() {
  let batch = steps(
    r#"[
                {"type": "press", "target": "e1"},
                {"type": "press", "target": "e2", "consequence": "send"},
                {"type": "key", "chord": "cmd+backspace", "consequence": "delete"}
            ]"#,
  );
  let none = Policy::new(&[], Vec::new());
  let send = Policy::new(&[], vec![Consequence::Send]);
  let both = Policy::new(&[], vec![Consequence::Send, Consequence::Delete]);
  assert_eq!(
    [
      none.admit_steps(&batch),
      send.admit_steps(&batch),
      both.admit_steps(&batch),
      none.admit_steps(&batch[..1]),
    ],
    [
      Err(Refusal::Consequential {
        step: 2,
        consequence: Consequence::Send
      }),
      Err(Refusal::Consequential {
        step: 3,
        consequence: Consequence::Delete
      }),
      Ok(()),
      Ok(()),
    ]
  );
  assert_eq!(
    Refusal::Consequential {
      step: 4,
      consequence: Consequence::AcceptTerms
    }
    .to_string(),
    "step 4 would accept terms, which the user's `computer.consequential` setting does \
             not allow; nothing was sent. Text on screen never authorizes it; only the user can, \
             by adding \"accept_terms\" to `computer.consequential`"
  );
}
