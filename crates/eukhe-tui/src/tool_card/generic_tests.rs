use std::time::{Duration, Instant};

use super::super::tests::{flat, theme, tiny_png};
use super::*;
use serde_json::json;

fn done_card(name: &str, args: Value, output: &str) -> ToolCallCard {
  let start = Instant::now();
  ToolCallCard {
    id: "t".into(),
    name: name.into(),
    args,
    run: crate::tool_card::ToolRun::Settled {
      started_at: Some(start),
      ended_at: start + Duration::from_millis(3),
      result: super::super::ToolResultView {
        content: vec![json!({ "type": "text", "text": output })],
        details: json!({}),
        is_error: false,
      },
    },
  }
}

fn result_mut(card: &mut ToolCallCard) -> &mut super::super::ToolResultView {
  let crate::tool_card::ToolRun::Settled { result, .. } = &mut card.run else {
    unreachable!("a settled card")
  };
  result
}

fn overview(card: &ToolCallCard) -> Vec<String> {
  flat(&render(card, 0, Detail::Overview, &theme(), 120, true))
}

fn image_card() -> ToolCallCard {
  let png = tiny_png(64, 32);
  let start = Instant::now();
  ToolCallCard {
    id: "t".into(),
    name: "custom".into(),
    args: json!({}),
    run: crate::tool_card::ToolRun::Settled {
      started_at: Some(start),
      ended_at: start + Duration::from_millis(3),
      result: super::super::ToolResultView {
        content: vec![
          json!({ "type": "text", "text": "done" }),
          json!({ "type": "image", "data": png, "mimeType": "image/png" }),
        ],
        details: json!({}),
        is_error: false,
      },
    },
  }
}

#[test]
fn a_read_renders_one_row_with_its_selector_and_line_count() {
  let output = "[src/media.ts#AA10]\n".to_string()
    + &(43..=54)
      .map(|n| format!("{n}:    height: 1036,"))
      .collect::<Vec<_>>()
      .join("\n");
  let card = done_card(
    "read",
    json!({ "path": "src/media.ts:44-52", "i": "Reading the media table" }),
    &output,
  );
  for detail in [Detail::Overview, Detail::Details] {
    assert_eq!(
      flat(&render(&card, 0, detail, &theme(), 120, true)),
      vec!["   ok read  src/media.ts:44-52 - 13 lines - 3ms"]
    );
  }
}

#[test]
fn an_edit_renders_its_path_and_row_counts() {
  let input = "[src/media.ts#AA10]\nPUT >45:\n+  /** wallpaper */\n+  \"heph-forge\": {\n+    width: 2952,\n+  },\nCUT 50.=51\nPUT 60.=60:\n+    alt: \"x\",";
  let card = done_card(
    "edit",
    json!({ "input": input, "i": "Registering the wallpaper" }),
    "[src/media.ts#2F60]\n38:  \"ben-davis-site-tour\": {\n... 11 more lines",
  );
  assert_eq!(overview(&card), ["   ok edit  src/media.ts - +5 -3 - 3ms"]);
  let additions_only = done_card(
    "edit",
    json!({ "input": "[a.rs#1111]\nPUT >2:\n+x\n[b.rs#2222]\nPUT <1:\n+y" }),
    "ok",
  );
  assert_eq!(
    overview(&additions_only),
    ["   ok edit  a.rs ; b.rs - +2 - 3ms"]
  );
}

fn edit_card(details: Value) -> ToolCallCard {
  let mut card = done_card(
    "edit",
    json!({ "input": "[src/hello.rs#AB12]\nPUT 2.=2:\n+    println!(\"Hello, world!\");" }),
    "[src/hello.rs#CD34]\n1:fn greet() {\n2:    println!(\"Hello, world!\");\n3:}",
  );
  result_mut(&mut card).details = details;
  card
}

fn hello_diff() -> Value {
  json!({ "files": [{
      "path": "src/hello.rs",
      "change": "updated",
      "diff": " 1|fn greet() {\n-2|    println!(\"Helo world\");\n+2|    println!(\"Hello, world!\");\n 3|}",
  }]})
}

#[test]
fn an_edit_shows_its_diff_at_every_level() {
  let card = edit_card(hello_diff());
  let diff = vec![
    "   ok edit  src/hello.rs - +1 -1 - 3ms",
    "       1   fn greet() {",
    "       2 -     println!(\"Helo world\");",
    "       2 +     println!(\"Hello, world!\");",
    "       3   }",
  ];
  for detail in [Detail::Overview, Detail::Details] {
    assert_eq!(
      flat(&render(&card, 0, detail, &theme(), 100, true)),
      diff,
      "{detail:?}"
    );
  }
  // `all` adds the arguments and the output around the diff, which
  // stays where it always is: right under the summary.
  let all = flat(&render(&card, 0, Detail::All, &theme(), 100, true));
  assert_eq!(all[0], "   ok edit  src/hello.rs - +1 -1 - 3ms");
  assert_eq!(all[1], "       1   fn greet() {");
  assert!(
    all.windows(2).any(
      |pair| pair[0] == "      input: [src/hello.rs#AB12]" && pair[1] == "             PUT 2.=2:"
    ),
    "{all:?}"
  );
  assert!(
    all
      .iter()
      .any(|row| row == "       2 +     println!(\"Hello, world!\");"),
    "{all:?}"
  );
  assert!(all.iter().any(|row| row == "       3   }"), "{all:?}");
  assert!(!all.iter().any(|row| row.contains("CD34")), "{all:?}");
}

#[test]
fn an_edit_without_a_diff_keeps_its_summary_row() {
  for details in [
    json!({}),
    json!({ "diff": "-2|old\n+2|new" }),
    json!({ "files": [{ "path": "src/hello.rs", "diff": "" }] }),
  ] {
    let card = edit_card(details);
    assert_eq!(
      flat(&render(&card, 0, Detail::Details, &theme(), 100, true)),
      vec!["   ok edit  src/hello.rs - +1 -1 - 3ms"]
    );
  }
}

/// A long diff renders whole at every detail level: the change is
/// never behind the tool output's expansion.
#[test]
fn a_long_diff_renders_whole_at_every_level() {
  let diff: Vec<String> = (1..=30).map(|n| format!("+{n}|line {n}")).collect();
  let card = edit_card(json!({ "files": [{ "path": "a.txt", "diff": diff.join("\n") }] }));
  for detail in [Detail::Overview, Detail::Details, Detail::All] {
    let rows = flat(&render(&card, 0, detail, &theme(), 100, true));
    assert!(
      rows.iter().any(|row| row == "      30 + line 30"),
      "{detail:?} cut the diff: {rows:?}"
    );
    assert!(
      !rows.iter().any(|row| row.contains("Ctrl+O")),
      "{detail:?} capped the diff: {rows:?}"
    );
  }
}

#[test]
fn write_grep_glob_and_other_tools_summarize_their_arguments() {
  let check = |name, args, output, expected: &str| {
    assert_eq!(overview(&done_card(name, args, output)), [expected]);
  };
  check(
    "write",
    json!({"path":"notes.txt","content":"one\ntwo\nthree\n"}),
    "wrote notes.txt",
    "   ok write  notes.txt - 3 lines (14B) - 1 line - 3ms",
  );
  check(
    "grep",
    json!({"pattern":"fn main","path":"src","i":"Finding main"}),
    "[src/main.rs#1234]\n*1:fn main() {}",
    "   ok grep  fn main in src - 2 lines - 3ms",
  );
  check(
    "glob",
    json!({"path":"**/*.rs"}),
    "a.rs\nb.rs",
    "   ok glob  **/*.rs - 2 lines - 3ms",
  );
  check(
    "web_search",
    json!({"i":"Searching the docs","query":"ratatui wrap","limit":3}),
    "result",
    "   ok web_search  ratatui wrap - 1 line - 3ms",
  );
  check(
    "memo",
    json!({"i":"Noting the plan","count":2}),
    "",
    "   ok memo  Noting the plan - 3ms",
  );
  check(
    "zoom",
    json!({"id":0,"n":8}),
    "0+4|Japan\n4+4|work",
    "   ok zoom  0+8 0+4|Japan - 2 lines - 3ms",
  );
  check(
    "zoom",
    json!({"id":1,"n":1}),
    "1+1|Beppu\nsecond line",
    "   ok zoom  1+1 Beppu - 2 lines - 3ms",
  );
}

#[test]
fn a_failed_call_shows_its_output_below_the_row() {
  let mut card = done_card(
    "read",
    json!({ "path": "src/lib.rs" }),
    "no such file: src/lib.rs\n  at read",
  );
  result_mut(&mut card).is_error = true;
  for detail in [Detail::Overview, Detail::Details, Detail::All] {
    let rows = flat(&render(&card, 0, detail, &theme(), 120, true));
    assert_eq!(rows[0], "   x  read  src/lib.rs - 2 lines - 3ms");
    assert!(
      rows.ends_with(&[
        "      | no such file: src/lib.rs".to_string(),
        "      |   at read".to_string(),
      ]),
      "{rows:?}"
    );
  }
}

#[test]
fn a_running_card_is_one_row_that_settles_in_place() {
  let card = ToolCallCard {
    id: "t".into(),
    name: "read".into(),
    args: json!({ "path": "src/lib.rs" }),
    run: crate::tool_card::ToolRun::Running {
      started_at: Some(Instant::now()),
    },
  };
  assert_eq!(overview(&card), ["   .  read  src/lib.rs"]);
  let settled = done_card("read", json!({ "path": "src/lib.rs" }), "one\ntwo");
  assert_eq!(
    overview(&settled),
    ["   ok read  src/lib.rs - 2 lines - 3ms"]
  );
}

#[test]
fn the_expanded_detail_hangs_the_arguments_and_the_output_below() {
  let card = done_card("read", json!({ "path": "src/lib.rs" }), "one\ntwo");
  assert_eq!(
    flat(&render(&card, 0, Detail::All, &theme(), 120, true)),
    vec![
      "   ok read  src/lib.rs - 2 lines - 3ms",
      "      path: src/lib.rs",
      "      | one",
      "      | two",
    ]
  );
}

#[test]
fn shown_image_blocks_render_their_metadata_row_below_the_output() {
  let card = image_card();
  let rows = flat(&render(&card, 0, Detail::All, &theme(), 120, true));
  assert!(
    rows.iter().any(|r| r == "      [image/png - 64x32]"),
    "got: {rows:?}"
  );
  assert!(!rows.iter().any(|r| r.contains("[Image:")));
}

#[test]
fn hidden_image_blocks_fall_back_to_placeholder_text() {
  let card = image_card();
  let rows = flat(&render(&card, 0, Detail::All, &theme(), 120, false));
  // TS renders the hidden-image text without dimensions
  // (includeImageDimensions: false in the interactive transcript).
  assert!(
    rows.iter().any(|r| r.contains("[Image: [image/png]]")),
    "got: {rows:?}"
  );
  assert!(!rows.iter().any(|r| r.contains("[image/png -")));
}

#[test]
fn image_blocks_without_payload_data_render_no_rows() {
  let mut card = image_card();
  card.run = crate::tool_card::ToolRun::Settled {
    started_at: None,
    ended_at: Instant::now(),
    result: super::super::ToolResultView {
      content: vec![json!({ "type": "image", "mimeType": "image/png" })],
      details: json!({}),
      is_error: false,
    },
  };
  let rows = flat(&render(&card, 0, Detail::All, &theme(), 120, true));
  assert!(!rows.iter().any(|r| r.contains("[image/png")));
}

/// At the default detail the one-row card still carries its images:
/// the metadata row per shown image, the `[Image: mime]` row per
/// hidden one (never both forms, never the folded text output).
#[test]
fn the_collapsed_card_keeps_its_image_rows() {
  let card = image_card();
  let shown = flat(&render(&card, 0, Detail::Details, &theme(), 120, true));
  let shown: Vec<&str> = shown.iter().map(|row| row.trim_end()).collect();
  assert_eq!(shown.len(), 2, "{shown:?}");
  assert!(shown[0].starts_with("   ok custom"), "{shown:?}");
  assert_eq!(shown[1], "      [image/png - 64x32]");
  let hidden = flat(&render(&card, 0, Detail::Details, &theme(), 120, false));
  let hidden: Vec<&str> = hidden.iter().map(|row| row.trim_end()).collect();
  assert_eq!(hidden.len(), 2, "{hidden:?}");
  assert!(hidden[0].starts_with("   ok custom"), "{hidden:?}");
  assert_eq!(hidden[1], "      [Image: [image/png]]");
  assert!(!hidden.iter().any(|row| row.contains("done")), "{hidden:?}");
}
