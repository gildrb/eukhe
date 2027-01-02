use std::fs;
use std::io::Read;
use std::path::Path;

use eukhe_types::acceptance::CheckSpec;
use serde::Deserialize;

const MAX_DECLARATION: u64 = 2 * 1024 * 1024;
const MAX_ASSET: u64 = 128 * 1024;
const MAX_FILES: usize = 64;
const MAX_ENTRIES: usize = 2048;

pub(super) fn discover(cwd: &Path) -> Vec<CheckSpec> {
  let cargo = text(&cwd.join("Cargo.toml")).and_then(|s| s.parse::<toml::Table>().ok());
  let package = cargo.as_ref().is_some_and(|doc| {
    doc
      .get("package")
      .and_then(|p| p.get("name"))
      .and_then(toml::Value::as_str)
      .is_some_and(|name| !name.trim().is_empty())
  });
  let node = node_command(cwd);
  let mut files = Assets::default();
  for dir in ["tests", "test", "__tests__"] {
    files.scan(cwd, &cwd.join(dir), 4, test_file);
  }
  files.scan(cwd, cwd, 0, test_file);
  if package || node.is_some() || regular(&cwd.join("pyproject.toml"), MAX_DECLARATION) {
    files.scan(cwd, &cwd.join("src"), 3, test_file);
  }

  let mut checks = Vec::new();
  let mut rust = Vec::new();
  let mut js = Vec::new();
  let mut python = Vec::new();
  let mut other = Vec::new();
  for path in files.paths {
    match extension(Path::new(&path)) {
      "rs" => rust.push(path),
      "py" => python.push(path),
      "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => js.push(path),
      _ => other.push(path),
    }
  }
  let fallback = !package && node.is_none() && python.is_empty();
  let workspace = || {
    cargo
      .as_ref()
      .and_then(|doc| doc.get("workspace"))
      .and_then(|w| w.get("members"))
      .and_then(toml::Value::as_array)
      .is_some_and(|members| !members.is_empty())
  };
  if let Some(makefile) = fallback.then(|| make_test(cwd)).flatten() {
    other.extend(rust);
    other.append(&mut js);
    other.push(makefile.to_owned());
    checks.push(command("make test", other));
  } else if package || (fallback && workspace()) {
    rust.push("Cargo.toml".to_owned());
    checks.push(command("cargo test --offline", rust));
  }
  if let Some(runner) = node {
    js.push("package.json".to_owned());
    checks.push(command(runner, js));
  }
  if !python.is_empty() {
    checks.push(python_check(cwd, python));
  }
  if let Ok(CheckSpec::Command {
    command: proof,
    protect,
    ..
  }) = super::command::bend_check(cwd, None, None)
  {
    checks.push(command(
      &format!("set -o pipefail; {proof} --verdict | grep -Fx 'ALL PROOFS CHECK'"),
      protect,
    ));
  }
  checks
}

fn command(command: &str, mut protect: Vec<String>) -> CheckSpec {
  protect.sort_unstable();
  CheckSpec::Command {
    command: command.to_owned(),
    expect: 0,
    timeout_ms: None,
    protect,
    strength: None,
  }
}

fn regular(path: &Path, limit: u64) -> bool {
  path
    .symlink_metadata()
    .is_ok_and(|m| m.is_file() && m.len() <= limit)
}

fn text(path: &Path) -> Option<String> {
  if !regular(path, MAX_DECLARATION) {
    return None;
  }
  let mut text = String::new();
  fs::File::open(path)
    .ok()?
    .take(MAX_DECLARATION + 1)
    .read_to_string(&mut text)
    .ok()?;
  (text.len() as u64 <= MAX_DECLARATION).then_some(text)
}

#[derive(Default)]
struct Assets {
  entries: usize,
  paths: Vec<String>,
}

impl Assets {
  fn scan(&mut self, root: &Path, dir: &Path, depth: usize, keep: fn(&Path) -> bool) {
    if self.entries >= MAX_ENTRIES
      || self.paths.len() >= MAX_FILES
      || !dir.symlink_metadata().is_ok_and(|m| m.is_dir())
    {
      return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
      return;
    };
    let remaining = MAX_ENTRIES - self.entries;
    let Ok(mut entries) = entries.take(remaining + 1).collect::<Result<Vec<_>, _>>() else {
      return;
    };
    self.entries += entries.len();
    if entries.len() > remaining {
      return;
    }
    entries.sort_by_cached_key(fs::DirEntry::file_name);
    for entry in entries {
      if self.paths.len() == MAX_FILES {
        break;
      }
      let Ok(kind) = entry.file_type() else {
        continue;
      };
      let name = entry.file_name();
      let Some(name) = name.to_str() else { continue };
      if name.starts_with('.') || matches!(name, "target" | "node_modules" | "__pycache__") {
        continue;
      }
      let path = entry.path();
      if kind.is_dir() && depth > 0 {
        self.scan(root, &path, depth - 1, keep);
      } else if kind.is_file() {
        let Ok(relative) = path.strip_prefix(root) else {
          continue;
        };
        if keep(relative) && regular(&path, MAX_ASSET) {
          if let Some(path) = relative.to_str() {
            self.paths.push(path.to_owned());
          }
        }
      }
    }
  }
}

fn extension(path: &Path) -> &str {
  path
    .extension()
    .and_then(|s| s.to_str())
    .unwrap_or_default()
}

fn test_file(path: &Path) -> bool {
  let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
    return false;
  };
  if extension(path) == "py" {
    return stem.starts_with("test_")
      || stem.ends_with("_test")
      || matches!(stem, "test" | "tests");
  }
  let in_tests = path
    .iter()
    .any(|s| s == "tests" || s == "test" || s == "__tests__");
  match extension(path) {
    "rs" => in_tests || stem == "tests" || stem.ends_with("_tests"),
    "js" | "mjs" | "cjs" | "jsx" | "ts" | "mts" | "cts" | "tsx" => {
      in_tests || stem == "test" || matches!(extension(Path::new(stem)), "test" | "spec")
    }
    "sh" | "bash" | "rb" | "go" | "c" | "cpp" => {
      in_tests || stem.starts_with("test") || stem.ends_with("_test")
    }
    _ => false,
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Package {
  scripts: Scripts,
  package_manager: Option<String>,
}

#[derive(Deserialize)]
struct Scripts {
  test: String,
  pretest: Option<String>,
  posttest: Option<String>,
}

fn setup_or_release(script: &str) -> bool {
  script
    .split(|c: char| c.is_whitespace() || ";&|".contains(c))
    .any(|word| {
      matches!(
        word.trim_start_matches('@'),
        "install"
          | "ci"
          | "publish"
          | "deploy"
          | "release"
          | "bootstrap"
          | "curl"
          | "wget"
          | "dlx"
          | "npx"
          | "bunx"
      )
    })
}

fn node_command(cwd: &Path) -> Option<&'static str> {
  let package: Package = serde_json::from_str(&text(&cwd.join("package.json"))?).ok()?;
  let scripts = package.scripts;
  if matches!(
    scripts.test.split_whitespace().next()?,
    "echo" | "exit" | "true" | "false" | ":"
  ) || setup_or_release(&scripts.test)
    || scripts.pretest.as_deref().is_some_and(setup_or_release)
    || scripts.posttest.as_deref().is_some_and(setup_or_release)
  {
    return None;
  }
  let manager = if let Some(declared) = package.package_manager.as_deref() {
    declared.split('@').next()?
  } else {
    let mut locks = [
      ("pnpm-lock.yaml", "pnpm"),
      ("yarn.lock", "yarn"),
      ("bun.lock", "bun"),
      ("bun.lockb", "bun"),
      ("package-lock.json", "npm"),
      ("npm-shrinkwrap.json", "npm"),
    ]
    .into_iter()
    .filter_map(|(file, runner)| regular(&cwd.join(file), u64::MAX).then_some(runner));
    let runner = locks.next().unwrap_or("npm");
    if locks.any(|other| other != runner) {
      return None;
    }
    runner
  };
  match manager {
    "npm" => Some("npm test --offline"),
    "pnpm" => {
      Some("COREPACK_ENABLE_NETWORK=0 npm_config_manage_package_manager_versions=false pnpm test")
    }
    "yarn" => Some("COREPACK_ENABLE_NETWORK=0 YARN_ENABLE_NETWORK=0 yarn test"),
    "bun" => Some("bun --no-install run test"),
    _ => None,
  }
}

fn unittest_suite(source: &str) -> bool {
  let mut module = false;
  let mut direct = false;
  let mut suite = false;
  for line in source.lines() {
    let line = line
      .split_once('#')
      .map_or(line, |(code, _)| code)
      .trim_end();
    if line.is_empty() || line.starts_with(char::is_whitespace) {
      continue;
    }
    let mut words = line.split_ascii_whitespace();
    match (words.next(), words.next()) {
      (Some("import"), Some("unittest")) if words.next().is_none() => module = true,
      (Some("from"), Some("unittest")) if words.eq(["import", "TestCase"]) => direct = true,
      (Some("class"), Some(_)) => {
        let Some((_, rest)) = line.split_once('(') else {
          return false;
        };
        let Some((base, tail)) = rest.split_once(')') else {
          return false;
        };
        let imported = match base.trim() {
          "unittest.TestCase" => module,
          "TestCase" => direct,
          _ => false,
        };
        if !imported || !tail.trim_start().starts_with(':') {
          return false;
        }
        suite = true;
      }
      (Some("def"), Some(name)) if name.starts_with("test") => return false,
      (Some("async"), Some("def")) => return false,
      _ => {}
    }
  }
  suite
}

fn python_check(cwd: &Path, mut files: Vec<String>) -> CheckSpec {
  let under = |dir: &str| files.iter().all(|f| Path::new(f).starts_with(dir));
  let mut runner = if under("tests") {
    "python -m pytest tests"
  } else if under("test") {
    "python -m pytest test"
  } else {
    "python -m pytest"
  };
  let count = files.len();
  for file in ["pytest.ini", "pytest.toml", "conftest.py"] {
    if regular(&cwd.join(file), MAX_DECLARATION) {
      files.push(file.to_owned());
    }
  }
  if text(&cwd.join("pyproject.toml")).is_some_and(|s| {
    s.contains("[tool.pytest")
      || s.parse::<toml::Table>().is_ok_and(|doc| {
        doc
          .get("tool")
          .and_then(|tool| tool.get("pytest"))
          .is_some()
      })
  }) {
    files.push("pyproject.toml".to_owned());
  }
  let parent = files.first().and_then(|f| Path::new(f).parent());
  if files.len() == count
    && files.iter().all(|file| {
      let path = Path::new(file);
      path.parent() == parent
        && path
          .file_name()
          .and_then(|name| name.to_str())
          .is_some_and(|name| name.starts_with("test"))
        && text(&cwd.join(file)).is_some_and(|s| unittest_suite(&s))
    })
  {
    runner = match parent.and_then(Path::to_str) {
      Some("tests") => "python -m unittest discover -s tests",
      Some("test") => "python -m unittest discover -s test",
      Some("") => "python -m unittest discover",
      _ => runner,
    };
  }
  command(runner, files)
}

fn make_test(cwd: &Path) -> Option<&'static str> {
  let file = ["GNUmakefile", "makefile", "Makefile"]
    .into_iter()
    .find(|name| cwd.join(name).symlink_metadata().is_ok())?;
  let source = text(&cwd.join(file))?;
  let mut lines = source.lines();
  while let Some(line) = lines.next() {
    let Some((target, rule)) = line.split_once(':') else {
      continue;
    };
    if target.trim_matches(' ') != "test" || rule.trim_start().starts_with('=') {
      continue;
    }
    let rule = rule.split('#').next()?.trim();
    if rule.contains('=') || setup_or_release(rule) {
      return None;
    }
    let mut runnable = !rule.is_empty();
    for recipe in lines.take_while(|line| line.starts_with('\t') || line.trim().is_empty()) {
      if setup_or_release(recipe) {
        return None;
      }
      runnable |= !recipe.trim().is_empty() && !recipe.trim_start().starts_with('#');
    }
    return runnable.then_some(file);
  }
  None
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io;

  fn project(files: &[(&str, &str)]) -> io::Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    for (name, body) in files {
      let path = dir.path().join(name);
      if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
      }
      fs::write(path, body)?;
    }
    Ok(dir)
  }

  #[test]
  fn proof_checks_cover_deep_helpers_and_reject_a_broken_import() -> io::Result<()> {
    let dir = project(&[
      ("PROOF.bend", "import ./suite/all.bend as Suite"),
      ("suite/all.bend", "import ../laws/a/b/c/d/e/check.bend as C"),
      (
        "LAWS.lock",
        r#"{"classify":{"code":["product/*"]},"spec":{"src/model.bend::expected":"hash"},"freeze":{"files":{"contract.md":"hash"}}}"#,
      ),
      ("contract.md", "frozen requirements"),
      ("product/current.bend", "def current() -> Nat:\n  4n"),
      ("src/model.bend", "def expected() -> Nat:\n  4n"),
      ("suite/support.bend", "import ./model.bend as M"),
      (
        "suite/model.bend",
        "import ../src/model.bend as M\nimport ../product/current.bend as P",
      ),
      ("bend/value.bend", "def actual() -> Nat:\n  4n"),
      ("other.bend", "law other:\n  {1n == 1n : Nat}"),
      ("laws/a/b/c/d/e/check.bend", ""),
    ])?;
    let root = dir.path();
    let deep = "laws/a/b/c/d/e/check.bend";
    fs::write(
      root.join(deep),
      format!(
        "# {}\nimport ../../../../../../suite/support.bend as S\n\
         import ../../../../../../bend/value.bend as V\nlaw value:\n  {{V/actual() == 4n : Nat}}",
        "x".repeat(usize::try_from(MAX_ASSET).map_err(io::Error::other)?)
      ),
    )?;
    for i in 0..=MAX_FILES {
      fs::write(root.join(format!("laws/helper{i}.bend")), "import Base")?;
    }
    let found = discover(root);
    let [CheckSpec::Command { protect, .. }] = found.as_slice() else {
      return Err(io::Error::other("expected a proof check"));
    };
    for path in [
      deep,
      "contract.md",
      "suite/all.bend",
      "suite/support.bend",
      "suite/model.bend",
      "src/model.bend",
      "other.bend",
    ] {
      assert!(protect.iter().any(|p| p == path), "{path}");
    }
    assert!(!protect.iter().any(|p| p == "bend/value.bend"));
    assert!(!protect.iter().any(|p| p == "product/current.bend"));
    fs::remove_file(root.join("suite/model.bend"))?;
    assert_eq!(discover(root), []);
    assert!(super::super::command::bend_check(root, Some("PROOF.bend"), None).is_err());
    fs::write(root.join("PROOF.bend"), "import Base")?;
    assert_eq!(discover(root), []);
    Ok(())
  }

  #[test]
  fn declared_suites_win_over_make_and_leave_implementation_editable() -> io::Result<()> {
    let dir = project(&[
      ("Makefile", "test:\n\t./check-everything\n"),
      ("Cargo.toml", "[package]\nname = 'demo'"),
      ("src/lib.rs", "pub fn answer() -> u32 { 42 }"),
      ("tests/z.rs", "#[test] fn z() {}"),
      ("tests/a.rs", "#[test] fn a() {}"),
      ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
      ("pnpm-lock.yaml", ""),
      ("src/index.ts", "export const answer = 42"),
      ("src/index.test.ts", "test('answer', () => {})"),
      ("node_modules/x/bad.test.ts", ""),
    ])?;
    let found = discover(dir.path());
    let [CheckSpec::Command {
      command: cargo,
      protect: rust,
      ..
    }, CheckSpec::Command {
      command: node,
      protect: js,
      ..
    }] = found.as_slice()
    else {
      return Err(io::Error::other("expected exactly the two project suites"));
    };
    assert_eq!(cargo, "cargo test --offline");
    assert_eq!(rust, &["Cargo.toml", "tests/a.rs", "tests/z.rs"]);
    assert!(node.ends_with("pnpm test"));
    assert_eq!(js, &["package.json", "src/index.test.ts"]);
    Ok(())
  }

  #[test]
  fn placeholders_setup_and_unrelated_make_rules_are_not_checks() -> io::Result<()> {
    let dir = project(&[
      ("Makefile", "check: test\n.PHONY: test\ntest := nope\n"),
      ("pyproject.toml", "[project]\nname = 'demo'"),
      ("Cargo.toml", "[dependencies]\n"),
    ])?;
    for scripts in [
      r#"{"test":"echo \"Error: no test specified\" && exit 1"}"#,
      r#"{"test":"   "}"#,
      r#"{"test":"node --test","posttest":"npm publish"}"#,
      r#"{"pretest":"npm ci","test":"jest"}"#,
      r#"{"build":"webpack"}"#,
    ] {
      fs::write(
        dir.path().join("package.json"),
        format!(r#"{{"scripts":{scripts}}}"#),
      )?;
      assert!(discover(dir.path()).is_empty(), "{scripts}");
    }
    Ok(())
  }

  #[test]
  fn make_requires_a_real_test_rule_and_snapshots_the_runner() -> io::Result<()> {
    let dir = project(&[
      ("Makefile", "test:\n\t./tests/run.sh\n"),
      ("tests/run.sh", "test -e result"),
      ("run.sh", "echo hello"),
    ])?;
    assert_eq!(
      discover(dir.path()),
      [command(
        "make test",
        vec!["Makefile".into(), "tests/run.sh".into()]
      )]
    );
    fs::write(
      dir.path().join("Makefile"),
      "test: bootstrap\n\t./tests/run.sh",
    )?;
    assert_eq!(discover(dir.path()), []);
    Ok(())
  }

  #[test]
  fn python_does_not_mistake_mock_imports_for_a_unittest_suite() -> io::Result<()> {
    let dir = project(&[(
      "tests/test_file.py",
      "from unittest.mock import patch\n# unittest.TestCase\ndef test_read(): assert read()",
    )])?;
    let files = || vec!["tests/test_file.py".to_owned()];
    assert_eq!(
      discover(dir.path()),
      [command("python -m pytest tests", files())]
    );
    fs::write(
      dir.path().join("tests/test_file.py"),
      "import unittest\nclass TestFile(unittest.TestCase):\n def test_read(self): self.assertTrue(read())",
    )?;
    assert_eq!(
      discover(dir.path()),
      [command("python -m unittest discover -s tests", files())]
    );
    fs::write(
      dir.path().join("tests/test_file.py"),
      "from unittest import TestCase\nclass TestFile(TestCase): pass\ndef test_write(): assert write()",
    )?;
    assert_eq!(
      discover(dir.path()),
      [command("python -m pytest tests", files())]
    );
    Ok(())
  }

  #[cfg(unix)]
  #[test]
  fn discovery_never_follows_external_declarations_or_test_trees() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let outside = project(&[
      ("package.json", r#"{"scripts":{"test":"jest"}}"#),
      ("tests/test_wrong.py", "def test_wrong(): assert False"),
      ("PROOF.bend", "import ./LAWS.bend as L"),
      ("LAWS.bend", "import ./laws/a.bend as A"),
    ])?;
    let root = tempfile::tempdir()?;
    for file in ["package.json", "tests"] {
      symlink(outside.path().join(file), root.path().join(file))?;
    }
    symlink(outside.path(), root.path().join("verification"))?;
    assert_eq!(discover(root.path()), []);
    Ok(())
  }

  #[test]
  fn lockfiles_choose_script_runners_not_built_in_test_commands() -> io::Result<()> {
    for (lock, runner) in [
      ("package-lock.json", "npm test --offline"),
      ("yarn.lock", "yarn test"),
      ("bun.lockb", "bun --no-install run test"),
      ("bun.lock", "bun --no-install run test"),
    ] {
      let dir = project(&[
        ("package.json", r#"{"scripts":{"test":"node --test"}}"#),
        (lock, ""),
      ])?;
      assert!(matches!(
        discover(dir.path()).as_slice(),
        [CheckSpec::Command { command, .. }] if command.ends_with(runner)
      ));
    }
    Ok(())
  }

  #[test]
  fn bend_proof_uses_local_verdict_not_the_bootstrap_target() -> io::Result<()> {
    let dir = project(&[
      ("Makefile", "laws:\n\t./bootstrap\n"),
      ("verification/PROOF.bend", "import ./LAWS.bend as L"),
      ("verification/LAWS.bend", "import ./laws/a.bend as A"),
      ("verification/laws/a.bend", "law a_holds:\n"),
      ("verification/LAWS.lock", "{}"),
      ("verification/bend/a.bend", ""),
    ])?;
    let found = discover(dir.path());
    let [CheckSpec::Command {
      command, protect, ..
    }] = found.as_slice()
    else {
      return Err(io::Error::other("expected the proof check"));
    };
    assert!(command.contains("bend verification/PROOF.bend --verdict"));
    assert_eq!(
      protect,
      &[
        "verification/LAWS.bend",
        "verification/LAWS.lock",
        "verification/PROOF.bend",
        "verification/laws/a.bend"
      ]
    );
    Ok(())
  }

  #[test]
  fn large_test_trees_keep_the_same_baseline_regardless_of_creation_order() -> io::Result<()> {
    let dir = project(&[("tests/test_zz.py", "def test_z(): assert False")])?;
    for index in (0..MAX_FILES).rev() {
      fs::write(
        dir.path().join(format!("tests/test_{index:03}.py")),
        "def test_read(): assert read()",
      )?;
    }
    let expected = (0..MAX_FILES)
      .map(|index| format!("tests/test_{index:03}.py"))
      .collect();
    assert_eq!(
      discover(dir.path()),
      [command("python -m pytest tests", expected)]
    );
    Ok(())
  }
}
