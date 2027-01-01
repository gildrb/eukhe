use super::*;

fn labels(items: &[&str]) -> Vec<String> {
  items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn the_title_request_cuts_a_long_message() {
  let long = "é".repeat(TITLE_INPUT_CHARS + 10);
  let request = title_request(&long);
  assert_eq!(request.messages[1].content, "é".repeat(TITLE_INPUT_CHARS));
}

#[test]
fn titles_keep_the_first_nonempty_line_inside_the_frame() {
  for title in [
    "Title: --- ÉCOLE RUST ---",
    "ßETA TESTING NOW",
    "¿cómo usar .NET?",
    "「東京」  #1!",
    "one two three four five six seven eight nine ten eleven",
    "?!",
  ] {
    let tagged = format!("<title>\n  {title}  \nextra</title> tail");
    let remote = remote_reply_text(&title_request("x"), &tagged);
    for reply in [title, &tagged, &remote] {
      assert_eq!(normalize_title(reply).as_deref(), Some(title));
    }
  }
  assert_eq!(normalize_title("<title>  \n</title> tail"), None);
}

#[test]
fn a_judgment_requires_one_whole_declared_label() {
  let set = labels(&["A", "B", "a", "C++", "não sei", "answer"]);
  let request = judge_request("x", &set);
  let framed = format!("{} C++", request.prefill);
  assert_eq!(parse_label(&framed, &set), Some(3));
  let remote = remote_reply_text(&request, &framed);
  assert_eq!(parse_label(&remote, &set), Some(3));
  for (reply, expected) in [
    ("A", Some(0)),
    ("  b \n", Some(1)),
    ("a", Some(2)),
    ("NÃO SEI", Some(4)),
    ("answer", Some(5)),
    ("B. because", None),
    ("B because", None),
    ("B\nA", None),
    ("\"B\"", None),
    ("answer B", None),
    ("Answer: A.", None),
    ("Answer: A or B", None),
    ("", None),
  ] {
    assert_eq!(parse_label(reply, &set), expected, "{reply:?}");
  }
}

#[test]
fn a_label_can_itself_start_with_the_prefill() {
  let set = labels(&["A", "Answer: A"]);
  let request = judge_request("x", &set);
  let reply = remote_reply_text(&request, "Answer: Answer: A");
  assert_eq!(parse_label(&reply, &set), Some(1));
  let conflicting = remote_reply_text(&request, "Answer: A\nAnswer: A");
  assert_eq!(parse_label(&conflicting, &set), None);
}

#[test]
fn duplicate_labels_do_not_pick_an_arbitrary_answer() {
  let set = labels(&["Go", "Go", "GO"]);
  assert_eq!(parse_label("Go", &set), None);
  assert_eq!(parse_label("go", &set), None);
  assert_eq!(parse_label("GO", &set), Some(2));
  assert_eq!(parse_label(" ", &labels(&[""])), None);
}

#[test]
fn translation_preserves_the_target_tag_and_multiline_source_without_assuming_english() {
  let source = "Qual é a saída?\nÀ esquerda.";
  let request = translate_request(" zh-Hant ", source);
  let prompt = &request.messages[0].content;
  assert!(prompt.contains("zh-Hant"));
  assert!(!prompt.contains("English"));
  assert!(prompt.ends_with(source));
  let reply = remote_reply_text(&request, "zh-Hant: 出口在哪裡？\n在左邊。");
  assert_eq!(
    translation_text("zh-Hant", source, &reply).as_deref(),
    Ok("出口在哪裡？\n在左邊。")
  );
}

#[test]
fn an_unchanged_echo_is_a_failed_translation() {
  let german = || "German".to_owned();
  assert_eq!(
    [
      translation_text("de", "hello", "  Hallo \n"),
      translation_text("de", "hello", "Hello!"),
      translation_text("de", "good morning, my friend", "Good morning, my friend."),
      translation_text("de", "hello", "  "),
      translation_text("de", "42", "42"),
    ],
    [
      Ok("Hallo".to_owned()),
      Err(TranslationError::Unchanged { language: german() }),
      Err(TranslationError::Unchanged { language: german() }),
      Err(TranslationError::Empty { language: german() }),
      Ok("42".to_owned()),
    ]
  );
}

#[test]
fn remote_replies_read_like_worker_replies() {
  let title = title_request("x");
  let translate = translate_request("de", "x");
  let mut empty = title_request("x");
  empty.prefill.clear();
  assert_eq!(
    (
      remote_reply_text(&title, "<title>Fix the build</title>\nextra"),
      remote_reply_text(&title, "Fix the build"),
      remote_reply_text(&translate, " Guten Morgen "),
      remote_reply_text(&empty, " Fix the build</title>\nextra"),
    ),
    (
      "Fix the build".to_owned(),
      "Fix the build".to_owned(),
      "Guten Morgen ".to_owned(),
      "Fix the build".to_owned(),
    )
  );
}

#[test]
fn translation_normalization_preserves_language_and_error_ordering() {
  assert_eq!(language_name("  DE "), "German");
  assert_eq!(
    translation_text("de", "Hello", "   "),
    Err(TranslationError::Empty {
      language: "German".to_owned(),
    })
  );
  assert_eq!(translation_text("de", "42", "42"), Ok("42".to_owned()));
  assert_eq!(
    translation_text("de", "Hello!", " hello "),
    Err(TranslationError::Unchanged {
      language: "German".to_owned(),
    })
  );
}
