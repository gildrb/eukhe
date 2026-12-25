#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// - the render routes are flat tables (one arm per route); splitting them
//   would add indirection without changing the flow.
#![allow(clippy::too_many_lines)]
// - widget state structs carry independent flag bits; a nested struct
//   would add indirection without changing the shape.
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
// - the futures are bounded by the surface's lifetime; boxing them would
//   add an allocation to the steady-state loop.
#![allow(clippy::large_futures)]
// - the wrappers preserve a uniform Result-returning API surface; unwrap
//   removals would ripple through the callers without changing behavior.
#![allow(clippy::unnecessary_wraps)]

use std::io::Read;

fn main() {
  let path = std::env::args().nth(1).expect("corpus path");
  let mut raw = String::new();
  std::fs::File::open(&path)
    .expect("open corpus")
    .read_to_string(&mut raw)
    .expect("read corpus");
  let cases: Vec<(String, usize)> = serde_json::from_str(&raw).expect("parse corpus");
  let mut out = String::from("[");
  for (i, (line, width)) in cases.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    let chunks = eukhe_tui::editor::word_wrap_line(line, *width, None);
    out.push('[');
    for (j, c) in chunks.iter().enumerate() {
      if j > 0 {
        out.push(',');
      }
      out.push_str(
        &serde_json::json!({
            "text": c.text,
            "startIndex": c.start_index,
            "endIndex": c.end_index,
        })
        .to_string(),
      );
    }
    out.push(']');
  }
  out.push(']');
  println!("{out}");
}
