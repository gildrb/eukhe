use serde_json::json;

use super::*;

fn run(command: &str, status: i64, output: &str) -> Run {
  Run {
    details: json!({
        "version": BASH_VERSION,
        "steps": [{ "step": 1, "command": command, "status": status }],
        "end": { "kind": "finished", "status": status },
    }),
    output: output.to_owned(),
  }
}

/// The judge reads the newest runs within the bound, the tail of each
/// output and the last steps of each run, and is told what was left out.
#[test]
fn runs_are_bounded_newest_first() {
  let long = "x".repeat(MAX_OUTPUT_CHARS) + "END";
  let runs: Vec<Run> = (0..MAX_RUNS)
    .map(|index| run(&format!("cmd{index}"), 0, &long))
    .collect();
  let text = render(&runs, &HashMap::new(), true).expect("runs");
  assert!(
    text.chars().count() <= MAX_RUNS_CHARS + 200,
    "{}",
    text.len()
  );
  assert!(text.contains("earlier runs left out"), "{text}");
  assert!(text.contains("`cmd0` exited 0"), "the newest run is kept");
  assert!(
    !text.contains(&format!("`cmd{}`", MAX_RUNS - 1)),
    "the oldest is left out"
  );
  assert!(text.contains(&format!(
    "output, its last {MAX_OUTPUT_CHARS} characters:\n{}END",
    "x".repeat(MAX_OUTPUT_CHARS - 3)
  )));
  let steps: Vec<Value> = (1..=30)
    .map(|step| json!({ "step": step, "command": "true", "status": 0 }))
    .collect();
  let many = Run {
    details: json!({ "version": BASH_VERSION, "steps": steps, "end": { "kind": "finished", "status": 0 } }),
    output: String::new(),
  };
  let text = render(&[many], &HashMap::new(), false).expect("a run");
  assert!(
    text.contains("(10 earlier steps left out)\nstep 11 `true` exited 0\n"),
    "{text}"
  );
  assert!(!text.contains("step 10 "), "{text}");
}
