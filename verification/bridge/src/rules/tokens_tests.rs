use std::path::PathBuf;

use super::*;

fn file() -> PathBuf {
  PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/apps/dashboard/ui/src/tokens.stylex.ts")
}

/// `source` with each generated block's lines (between its marker
/// lines) replaced by the core's.
fn generated(source: &str) -> String {
  let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
  for block in blocks() {
    let start = lines
      .iter()
      .position(|line| line.starts_with(&format!("  // block {}: ", block.name)))
      .unwrap_or_else(|| panic!("tokens.stylex.ts has no block {}", block.name));
    let end = lines[start..]
      .iter()
      .position(|line| *line == format!("  // end of block {}", block.name))
      .unwrap_or_else(|| panic!("block {} of tokens.stylex.ts has no end", block.name))
      + start;
    lines.splice(start + 1..end, block.lines);
  }
  let mut text = lines.join("\n");
  text.push('\n');
  text
}

/// The token values of the web app are the compiled core's tables,
/// line for line.
#[test]
fn the_dashboard_token_file_holds_the_cores_tables() {
  let source = std::fs::read_to_string(file()).expect("tokens.stylex.ts");
  assert!(
    generated(&source) == source,
    "tokens.stylex.ts differs from verification/bend/tokens.bend: run `make dashboard-tokens`"
  );
}

#[test]
#[ignore = "writes the generated blocks of tokens.stylex.ts (`make dashboard-tokens`)"]
fn regenerate_dashboard_tokens() {
  let source = std::fs::read_to_string(file()).expect("tokens.stylex.ts");
  std::fs::write(file(), generated(&source)).expect("write tokens.stylex.ts");
}
