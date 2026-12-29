use super::*;

#[test]
fn descriptor_truncates_at_64_units() {
  let long = "hello world ".repeat(12);
  let d = descriptor(&long);
  assert_eq!(utf16_len(&d), 64);
  assert!(d.ends_with("..."));
}

#[test]
fn redact_hides_tokens_and_blobs() {
  let text = "api_token = \"abc123\" and 01234567890123456789012345678901234567890123456789012345678901234567890123456789";
  let red = redact_noise(text);
  assert!(red.contains("api_token=<redacted>"));
  assert!(red.contains("<blob>"));
}

#[test]
fn bash_preview_prefers_mutation_line() {
  let p = preview_bash_command("echo start && git commit -m x && ls");
  assert_eq!(p.text, "git commit -m x");
  assert_eq!(p.language, CodePreviewLanguage::Bash);
}

#[test]
fn bash_preview_simplifies_npm_run() {
  let p = preview_bash_command("npm run test -- --watch");
  assert_eq!(p.text, "npm test -- --watch");
}

#[test]
fn bash_preview_heredoc_python() {
  let cmd = "python3 <<'EOF'\nprint('hi')\nEOF";
  let p = preview_bash_command(cmd);
  assert_eq!(p.text, "print('hi')");
}

#[test]
fn python_preview_file_operation() {
  let code = "p = Path('src/a.ts')\nprint('x')\np.write_text('data')";
  let p = preview_python_code(code);
  assert_eq!(p.text, "write src/a.ts");
  assert_eq!(p.language, CodePreviewLanguage::Python);
}

#[test]
fn python_preview_bash_skill_call() {
  let code = "print('x')\nawait bash(\"git status --porcelain\")";
  let p = preview_python_code(code);
  assert_eq!(p.language, CodePreviewLanguage::Bash);
  assert_eq!(p.text, "git status --porcelain");
}

#[test]
fn python_cell_magic_preview() {
  let p = preview_ipython_code("%%bash\necho hi");
  assert_eq!(p.language, CodePreviewLanguage::Bash);
  assert_eq!(p.text, "echo hi");
}

#[test]
fn statement_lines_mask_multiline_strings() {
  let code = "x = \"\"\"\na\nb\n\"\"\"\nrun(1)";
  let lines = python_statement_lines(code);
  assert_eq!(lines[0], "x = \"\"\"");
  assert_eq!(lines[3].trim(), "");
  assert_eq!(lines[4], "run(1)");
}
