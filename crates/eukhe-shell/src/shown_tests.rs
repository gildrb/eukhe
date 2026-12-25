use super::*;

/// Regression (audit M3): a word with ESC, CR or a bidi override was
/// shown raw, so the prompt could hide part of the step.
#[test]
fn a_hidden_character_is_escaped_and_bash_reads_the_word_back() {
  let words = [
    "plain-word",
    "two words",
    "it's",
    "evil\u{1b}[2K\rsafe",
    "a\u{202e}txt.exe",
    "tab\there\nline",
    "back\\slash'\u{7f}",
  ];
  let shown: Vec<String> = words.iter().map(|word| quote(word)).collect();
  assert_eq!(
    shown,
    [
      "plain-word",
      "'two words'",
      "'it'\\''s'",
      "$'evil\\x1b[2K\\rsafe'",
      "$'a\\u202etxt.exe'",
      "$'tab\\there\\nline'",
      "$'back\\\\slash\\'\\x7f'",
    ]
  );
  assert!(shown.iter().all(|word| !word.chars().any(hidden)));
  // bash reads each shown word back as the word.
  let script = shown
    .iter()
    .map(|word| format!("printf '%s\\0' {word}"))
    .collect::<Vec<_>>()
    .join("; ");
  let out = std::process::Command::new("bash")
    .args(["-c", &script])
    .env("LC_ALL", "C.UTF-8")
    .output()
    .unwrap();
  let read: Vec<String> = out
    .stdout
    .split(|&byte| byte == 0)
    .filter(|part| !part.is_empty())
    .map(|part| String::from_utf8(part.to_vec()).unwrap())
    .collect();
  assert_eq!(read, words);
}

#[test]
fn visible_keeps_lines_and_escapes_the_rest() {
  assert_eq!(
    visible("print(1)\n\tx = '\u{1b}[31m'\u{2066}"),
    "print(1)\n\tx = '\\u{1b}[31m'\\u{2066}"
  );
}
