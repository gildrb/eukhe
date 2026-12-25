use eukhe_desktop::{
  ElementRef, Error, GlobalRect, Refusal, StaleCause, StaleRef, Unverified, WindowId,
};

use super::*;

fn target(reference: &str) -> ElementRef {
  reference
    .parse()
    .unwrap_or_else(|error| panic!("{reference}: {error:?}"))
}

/// One line per step: what it did, why a step was refused or left
/// unconfirmed (the desktop's own typed reason), and which steps the
/// batch never ran.
#[test]
fn a_report_names_each_steps_effect() {
  let steps = [
    Step::Press {
      target: target("e1"),
    },
    Step::SetValue {
      target: target("e2"),
      value: "x".to_owned(),
    },
    Step::Press {
      target: target("e3"),
    },
    Step::Press {
      target: target("e4"),
    },
  ];
  let stale = Error::Refused(Refusal::StaleRef(StaleRef {
    reference: target("e3"),
    cause: StaleCause::Expired,
  }));
  let refused = stale.to_string();
  let effects = ActReport {
    steps: vec![
      Effect::Confirmed {
        done: Done::Delivered,
      },
      Effect::Unverifiable {
        reason: Unverified::InputFailed {
          detail: "the app stopped answering".into(),
        },
      },
      Effect::from(stale),
    ],
  };
  let kinds: Vec<&str> = steps.iter().map(kind).collect();
  let mut out = String::new();
  report(&mut out, &kinds, &effects);
  assert_eq!(
    out,
    format!(
      "1. press: confirmed\n2. set_value: unverifiable (input went out): {}\n\
                 3. press: refused: {refused}\n4. press: not run\n",
      Unverified::InputFailed {
        detail: "the app stopped answering".into()
      }
    )
  );
}

/// A window outside `computer.apps` is listed and marked.
#[test]
fn the_window_list_marks_apps_the_user_did_not_allow() {
  let window = |id: &str, app: &str, focus: Focus| Window {
    id: WindowId::new(id),
    title: "Draft".to_owned(),
    app: app.to_owned(),
    pid: None,
    bounds: GlobalRect {
      x: 10,
      y: 20,
      width: 800,
      height: 600,
    },
    focus,
  };
  let policy = Policy::new(&["TextEdit"], Vec::new());
  assert_eq!(
    windows(
      &[
        window("1", "TextEdit", Focus::Focused),
        window("2", "Mail", Focus::Unfocused)
      ],
      &policy
    ),
    "- id=1 app=\"TextEdit\" title=\"Draft\" at 10,20 800x600 focused\n\
             - id=2 app=\"Mail\" title=\"Draft\" at 10,20 800x600 (not in computer.apps)\n"
  );
}
