use super::*;

fn parse_script_text(script: &str) -> Result<ParsedScript, String> {
  parse_script(script).map_err(|e| e.to_string())
}

#[test]
fn a_literal_meta_parses_and_the_body_declares_it() {
  let script = "// review\nexport const meta = {\n  name: 'review',\n  description: \"Find bugs\",\n  phases: [{ title: 'Scan' }, 'Fix',],\n};\nreturn 1;";
  assert_eq!(
            parse_script_text(script),
            Ok(ParsedScript {
                meta: WorkflowMeta {
                    name: "review".to_owned(),
                    description: "Find bugs".to_owned(),
                    phases: vec!["Scan".to_owned(), "Fix".to_owned()],
                },
                body: "const meta = {\"name\":\"review\",\"description\":\"Find bugs\",\"phases\":[{\"title\":\"Scan\"},\"Fix\"]};\nreturn 1;".to_owned(),
            })
        );
}

#[test]
fn a_call_or_identifier_is_not_a_literal() {
  assert_eq!(
            parse_script_text("export const meta = { name: makeName(), description: 'd', phases: [] };"),
            Err("meta must be a pure literal: an identifier or call is not a literal at `(), description: 'd', ph`".to_owned())
        );
  assert_eq!(
            parse_script_text("export const meta = { name: `a${x}`, description: 'd', phases: [] };"),
            Err("meta must be a pure literal: a template substitution is not a literal at `{x}`, description: 'd', `".to_owned())
        );
}

#[test]
fn a_missing_field_or_meta_is_rejected() {
  assert_eq!(
    parse_script_text("export const meta = { name: 'a', phases: [] };"),
    Err("meta.description must be a non-empty string".to_owned())
  );
  assert_eq!(
    parse_script_text("return 1;"),
    Err(
      "a workflow script starts with `export const meta = { name, description, phases }`"
        .to_owned()
    )
  );
}
