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
fn runner_arguments_and_quoted_separators_are_source_not_commands() {
  let command = "npm run 'case; rm f' -- \"a && b\"";
  let p = preview_bash_command(&format!("cd work && {command} && pytest"));
  assert_eq!(p.text, command);
  let p = preview_bash_command("inspect && echo 'rm file' && uv run pytest");
  assert_eq!(p.text, "inspect");
}

#[test]
fn mutation_is_not_displaced_by_position_or_quoted_data() {
  let tail = " && check".repeat(90);
  let script = format!("echo 'a && rm x' && cp 'one; two' dest{tail}");
  assert_eq!(preview_bash_command(&script).text, "cp 'one; two' dest");
  let script = "inspect <<END\nrm ignored\nEND\nemit >> 'report file'";
  assert_eq!(preview_bash_command(script).text, "emit >> 'report file'");
}

#[test]
fn python_operation_uses_the_binding_at_the_call() {
  let code = "p = Path('old')\nif ready:\n    p.write_bytes(data)\np = Path('new')";
  assert_eq!(preview_ipython_code(code).text, "write old");
  let code = "p = Path('old')\np = resolve()\np.write_bytes(data)";
  assert_eq!(preview_ipython_code(code).text, "p.write_bytes(data)");
}

#[test]
fn shell_text_in_python_data_does_not_replace_the_statement() {
  let code = "log('bash(\"rm fake\")')\nwork()";
  let p = preview_ipython_code(code);
  assert_eq!(p.language, CodePreviewLanguage::Python);
  assert_eq!(p.text, "log('bash(\"rm fake\")')");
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
fn heredoc_input_cannot_hide_a_later_mutation() {
  let code = "python3 <<EOF\nprint('ok')\nEOF\nmv before after";
  assert_eq!(preview_bash_command(code).text, "mv before after");
  let code = "python3 script.py <<EOF\nrm ignored\nEOF";
  assert_eq!(preview_bash_command(code).text, "python3 script.py <<EOF");
}

#[test]
fn multiline_bash_call_preserves_quoted_arguments() {
  let code = "await bash(\n  \"runner 'a && b' && inspect\"\n)";
  let preview = preview_ipython_code(code);
  assert_eq!(preview.language, CodePreviewLanguage::Bash);
  assert_eq!(preview.text, "runner 'a && b'");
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
