use super::*;

fn window(trim_start: Option<usize>, append: Option<&str>) -> ToolOutputUpdate {
  ToolOutputUpdate::Window {
    trim_start,
    append: append.map(str::to_owned),
  }
}

fn set(text: &str) -> ToolOutputUpdate {
  ToolOutputUpdate::Set {
    set: text.to_owned(),
  }
}

#[test]
fn diffs_an_output_window_as_chord_diffs_the_string() {
  assert_eq!(output_change(Some("ab"), Some("ab")), None);
  assert_eq!(output_change(None, Some("ab")), Some(set("ab")));
  assert_eq!(
    output_change(Some("ab"), Some("abc")),
    Some(window(None, Some("c")))
  );
  assert_eq!(
    output_change(Some("a\nb\n"), Some("b\nc\n")),
    Some(window(Some(2), Some("c\n")))
  );
  assert_eq!(
    output_change(Some("a\nb\n"), Some("b\n")),
    Some(window(Some(2), None))
  );
  assert_eq!(output_change(Some("ab"), Some("xy")), Some(set("xy")));
}

#[test]
fn hands_each_change_to_the_watchers_of_its_conversation_and_settles_with_the_latest() {
  let board = LiveProgress::default();
  let (one, two) = (
    ConversationId::from_number(1),
    ConversationId::from_number(2),
  );
  let task = TaskId::from_number(7);
  let progress = |text: &str| SlotProgress {
    output: Some(text.to_owned()),
    ..SlotProgress::default()
  };
  let reported = Arc::new(Mutex::new("a".to_owned()));
  let source: Source = {
    let reported = Arc::clone(&reported);
    Box::new(move || progress(&reported.lock().unwrap_or_else(PoisonError::into_inner)))
  };
  let report = |text: &str| {
    *reported.lock().unwrap_or_else(PoisonError::into_inner) = text.to_owned();
  };
  board.start(one, task, source);
  board.publish(task);
  let seen = Arc::new(Mutex::new(Vec::new()));
  let deliver: Deliver = {
    let seen = Arc::clone(&seen);
    Arc::new(move |task_id, _progress, change| {
      seen
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((task_id, change.clone()));
    })
  };
  let (current, stop) = board.watch(one, Arc::clone(&deliver));
  let (other, stop_other) = board.watch(two, deliver);
  assert_eq!(
    (current, other),
    (HashMap::from([(task, progress("a"))]), HashMap::new())
  );
  report("ab");
  assert_eq!(board.publish(task), 1);
  stop();
  report("abc");
  board.publish(task);
  stop_other();
  // Reported after the last publication: the settle still carries it.
  report("abcd");
  assert_eq!(
    seen.lock().unwrap_or_else(PoisonError::into_inner).clone(),
    vec![(
      task,
      ProgressChange {
        output: Some(window(None, Some("b"))),
        details: None,
        diagnostics: None,
      }
    )]
  );
  // A settle reads it and keeps the call until its commit landed.
  assert_eq!(board.read(task), Some(progress("abcd")));
  assert_eq!(board.read(task), Some(progress("abcd")));
  board.remove(task);
  assert_eq!((board.read(task), board.publish(task)), (None, 0));
}
