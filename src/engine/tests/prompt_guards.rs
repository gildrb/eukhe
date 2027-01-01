#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::collections::BTreeSet;
use std::path::Path;

use eukhe_core::resources::skills::load_skills_from_dir;
use eukhe_core::session::prompts::layers;
use eukhe_core::session::prompts::system_prompt::{
  system_prompt_breakdown, BuildSystemPromptOptions, SegmentKind,
};

fn bundled_skills_dir() -> std::path::PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR"))
    .ancestors()
    .nth(2)
    .expect("workspace root")
    .join("skills")
}

fn sorted_bundled_skills() -> Vec<eukhe_core::resources::skills::Skill> {
  let skills_dir = bundled_skills_dir();
  let mut loaded = load_skills_from_dir(&skills_dir, "package");
  loaded
    .skills
    .sort_by(|left, right| left.name.cmp(&right.name));
  loaded.skills
}

#[test]
fn cached_prefix_is_stable_across_sessions() {
  let mut options = BuildSystemPromptOptions {
    cwd: "/first/cwd".to_string(),
    model_prompt_extras: Some("model guidance."),
    skills: sorted_bundled_skills(),
    selected_tools: Some(vec!["python"]),
    ..Default::default()
  };
  let first = system_prompt_breakdown(&options);

  options.cwd = "/completely/different".into();
  options.rlm_depth = Some(3);
  options.rlm_parent_agent = Some("orchestrator");
  options.generic_mcp_servers = vec!["slack".into(), "github".into()];
  options.context_files = vec![("AGENTS.md".into(), "Never commit main.".into())];
  options.prompt_guidelines = Some(vec!["prefer tabs".into()]);
  options.append_system_prompt = vec![eukhe_core::session::prompts::SourcedPrompt {
    origin: eukhe_core::session::prompts::PromptOrigin::Flag("--append-system-prompt"),
    text: "And one more thing.".into(),
  }];
  let second = system_prompt_breakdown(&options);

  assert_eq!(first.cached_prefix_len, second.cached_prefix_len);
  assert_eq!(
    &first.assembled[..first.cached_prefix_len],
    &second.assembled[..second.cached_prefix_len]
  );
  assert_eq!(
    &first.assembled[..first.cached_prefix_len],
    format!(
      "{}\n\nmodel guidance.",
      layers::static_prefix(eukhe_core::orchestration::refinement::HarnessMemory::Harness)
    )
  );

  let first_tail = &first.assembled[first.cached_prefix_len..];
  assert!(first_tail.contains("Working directory: /first/cwd"));
  assert!(first_tail.contains("Recursive agent depth: 0 (root)"));
  assert!(first_tail.contains("<skills>\n"));
  let second_tail = &second.assembled[second.cached_prefix_len..];
  assert!(second_tail.contains("/completely/different"));
  assert!(second_tail.contains("Enabled generic MCP servers: `github`, `slack`."));
  assert!(second_tail.contains("Recursive agent depth: 3 (not root)"));
  assert!(second_tail.contains("You are a child agent spawned by orchestrator."));
  let closing =
    eukhe_core::session::prompts::closing_block(None).expect("the layered prompt closes");
  assert!(second_tail.contains(&format!(
    "And one more thing.\n\n{closing}\n\n# Project Context"
  )));
  assert!(second_tail.ends_with("Working directory: /completely/different"));

  for segment in &first.segments {
    let inside = first
      .assembled
      .find(&segment.text)
      .is_some_and(|at| at < first.cached_prefix_len);
    assert_eq!(
      inside,
      segment.kind == SegmentKind::Static,
      "segment {} on the wrong side of the cache boundary",
      segment.name
    );
  }
}

const DESCRIPTION_LIMIT: usize = 1024;
const BODY_BUDGET: usize = 2560;

#[test]
fn bundled_skills_stay_within_the_prompt_budget() {
  let loaded = load_skills_from_dir(&bundled_skills_dir(), "package");
  assert_eq!(
    loaded.diagnostics,
    Vec::new(),
    "bundled skills load cleanly"
  );
  let names: BTreeSet<&str> = loaded
    .skills
    .iter()
    .map(|skill| skill.name.as_str())
    .collect();
  let mut descriptions = BTreeSet::new();
  for skill in &loaded.skills {
    let name = &skill.name;
    assert!(
      skill.description.len() <= DESCRIPTION_LIMIT,
      "{name}: description over {DESCRIPTION_LIMIT} bytes"
    );
    assert!(
      descriptions.insert(skill.description.as_str()),
      "{name}: description duplicates another skill's"
    );
    let text = std::fs::read_to_string(&skill.file_path).expect("read SKILL.md");
    let body = text
      .splitn(3, "---\n")
      .nth(2)
      .expect("SKILL.md has frontmatter");
    assert!(
            body.len() <= BODY_BUDGET,
            "{name}: SKILL.md body is {} bytes, budget {BODY_BUDGET}: move reference material to references/",
            body.len()
        );
    for link in body.split("](").skip(1) {
      let target = link.split(')').next().unwrap_or_default();
      if target.contains("://") {
        continue;
      }
      assert!(
        skill.base_dir.join(target).is_file(),
        "{name}: link {target:?} does not resolve"
      );
    }
    let Ok(cases) = std::fs::read_to_string(skill.base_dir.join("evals/cases.jsonl")) else {
      continue;
    };
    for line in cases.lines().filter(|line| !line.trim().is_empty()) {
      let case: serde_json::Value = serde_json::from_str(line)
        .unwrap_or_else(|error| panic!("{name}: eval case {line:?}: {error}"));
      assert!(
        case["prompt"].is_string() && case["expect"].is_string(),
        "{name}: eval case without prompt or expect: {line}"
      );
      let expected = &case["expect_skill"];
      assert!(
        expected.is_null() || expected.as_str().is_some_and(|skill| names.contains(skill)),
        "{name}: eval case names no bundled skill: {line}"
      );
    }
  }
}

#[test]
fn generic_mcp_skill_renders_in_the_prompt_inventory() {
  let options = BuildSystemPromptOptions {
    cwd: "/w".to_string(),
    skills: sorted_bundled_skills(),
    selected_tools: Some(vec!["python"]),
    ..Default::default()
  };
  let breakdown = system_prompt_breakdown(&options);
  let inventory = breakdown
    .segments
    .iter()
    .find(|segment| {
      matches!(segment.kind, SegmentKind::Dynamic) && segment.text.starts_with("<skills>")
    })
    .map(|segment| &segment.text)
    .expect("the skills inventory segment renders");
  assert!(
    inventory.lines().any(|line| line.starts_with("- mcp: ")),
    "a markdown skill's line names no python import:\n{inventory}"
  );
}
