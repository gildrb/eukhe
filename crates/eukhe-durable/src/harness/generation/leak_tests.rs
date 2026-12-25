use eukhe_ai::utils::json_parse::parse_json_with_repair;
use eukhe_types::pi_ai::JsonValue;
use serde_json::json;

use super::{scan, Leak, LeakedCall, Markup};

fn call(name: &str, arguments: JsonValue) -> LeakedCall {
  let JsonValue::Object(arguments) = arguments else {
    panic!("the test arguments must be a JSON object")
  };
  LeakedCall {
    name: name.to_owned(),
    arguments,
  }
}

/// The markup and the reason of a scan that finds broken markup.
fn scan_broken(text: &str) -> (Markup, String) {
  match scan(text) {
    Leak::Broken { markup, reason } => (markup, reason.to_string()),
    other @ (Leak::None | Leak::Calls { .. }) => panic!("not broken: {other:?}"),
  }
}

fn broken(markup: Markup, reason: &str) -> (Markup, String) {
  (markup, reason.to_owned())
}

#[test]
fn names_each_markup_family() {
  assert_eq!(
    [
      Markup::Hermes,
      Markup::Qwen3,
      Markup::QwenXml,
      Markup::Kimi,
      Markup::Dsml
    ]
    .map(Markup::as_str),
    ["hermes", "qwen3", "qwen-xml", "kimi", "dsml"]
  );
}

#[test]
fn plain_text_is_no_leak() {
  assert_eq!(scan("If a < b and c > d, run `ls` ~ done."), Leak::None);
  assert_eq!(scan(""), Leak::None);
}

#[test]
fn rebuilds_a_hermes_call_and_keeps_the_text_around_it() {
  let text = "Let me look.\n<tool_call>\n{\"name\": \"read\", \"arguments\": {\"path\": \"src/lib.rs\"}}\n</tool_call>\nThen I will edit it.";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Hermes,
      calls: vec![call("read", json!({"path": "src/lib.rs"}))],
      text: "Let me look.\n\nThen I will edit it.".to_owned(),
    }
  );
}

#[test]
fn rebuilds_two_hermes_sections_with_string_arguments_and_parameters_key() {
  let text = concat!(
    r#"<tool_call>{"name": "bash", "arguments": "{\"command\": \"ls\"}"}</tool_call>"#,
    "\n",
    r#"<tool_call>{"name": "read", "parameters": {"path": "a.rs"}}</tool_call>"#,
  );
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Hermes,
      calls: vec![
        call("bash", json!({"command": "ls"})),
        call("read", json!({"path": "a.rs"})),
      ],
      text: String::new(),
    }
  );
}

#[test]
fn rebuilds_two_qwen3_xml_calls_in_one_section() {
  let text = "Checking.\n<tool_call>\n<function=bash>\n<parameter=command>\nls -la\n</parameter>\n<parameter=timeout>\n30\n</parameter>\n</function>\n<function=read>\n<parameter=path>\nsrc/main.rs\n</parameter>\n</function>\n</tool_call>";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Qwen3,
      calls: vec![
        call("bash", json!({"command": "ls -la", "timeout": 30})),
        call("read", json!({"path": "src/main.rs"})),
      ],
      text: "Checking.".to_owned(),
    }
  );
}

#[test]
fn rebuilds_two_qwen_xml_elements_in_one_section() {
  let text = "<tool_calls><read path=\"a.rs\"/>\n<bash command='ls -la' />\n</tool_calls>Done.";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::QwenXml,
      calls: vec![
        call("read", json!({"path": "a.rs"})),
        call("bash", json!({"command": "ls -la"})),
      ],
      text: "Done.".to_owned(),
    }
  );
}

#[test]
fn rebuilds_two_kimi_calls_in_one_section() {
  let text = "I will read and list.\n<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>{\"path\": \"a.rs\"}<|tool_call_end|><|tool_call_begin|>functions.bash:1<|tool_call_argument_begin|>{\"command\": \"ls\"}<|tool_call_end|><|tool_calls_section_end|>";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Kimi,
      calls: vec![
        call("read", json!({"path": "a.rs"})),
        call("bash", json!({"command": "ls"})),
      ],
      text: "I will read and list.".to_owned(),
    }
  );
}

#[test]
fn rebuilds_a_dsml_call_with_fullwidth_pipes() {
  let text = "Run it.\n<｜DSML｜tool_calls>\n<｜DSML｜invoke name=\"bash\">\n<｜DSML｜parameter name=\"command\" string=\"true\">ls -la</｜DSML｜parameter>\n<｜DSML｜parameter name=\"timeout\" string=\"false\">30</｜DSML｜parameter>\n</｜DSML｜invoke>\n</｜DSML｜tool_calls>";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Dsml,
      calls: vec![call("bash", json!({"command": "ls -la", "timeout": 30}))],
      text: "Run it.".to_owned(),
    }
  );
}

#[test]
fn rebuilds_two_dsml_calls_with_ascii_pipes() {
  // A parameter without `string` keeps its raw text, as in omp.
  let text = "<|DSML|tool_calls><|DSML|invoke name=\"read\"><|DSML|parameter name=\"path\">42</|DSML|parameter></|DSML|invoke><|DSML|invoke name=\"bash\"><|DSML|parameter name=\"command\" string=\"true\">ls</|DSML|parameter></|DSML|invoke></|DSML|tool_calls> Done.";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Dsml,
      calls: vec![
        call("read", json!({"path": "42"})),
        call("bash", json!({"command": "ls"})),
      ],
      text: "Done.".to_owned(),
    }
  );
}

#[test]
fn ignores_markup_in_fences_and_code_spans() {
  let text = "Use this format:\n```\n<tool_call>{\"name\": \"bash\"}</tool_call>\n```\nand `<tool_calls>` too.";
  assert_eq!(scan(text), Leak::None);
  assert_eq!(scan("~~~\n<|tool_calls_section_begin|>"), Leak::None);
}

#[test]
fn finds_a_leak_after_a_fence() {
  let text = "```\n<tool_call>{}</tool_call>\n```\n<tool_call>{\"name\": \"bash\", \"arguments\": {}}</tool_call>";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Hermes,
      calls: vec![call("bash", json!({}))],
      text: "```\n<tool_call>{}</tool_call>\n```".to_owned(),
    }
  );
}

#[test]
fn scans_only_the_first_family() {
  let text =
    "<tool_call>{\"name\": \"a\", \"arguments\": {}}</tool_call> <|tool_calls_section_begin|>junk";
  assert_eq!(
    scan(text),
    Leak::Calls {
      markup: Markup::Hermes,
      calls: vec![call("a", json!({}))],
      text: "<|tool_calls_section_begin|>junk".to_owned(),
    }
  );
}

#[test]
fn broken_hermes_calls() {
  // The relaxed dialect reads `{name: bash}` (an unquoted key and a
  // bareword), as omp does; an object with no close brace stays broken.
  let bad_json = parse_json_with_repair("{\"name\": \"bash\", \"arguments\": {}").unwrap_err();
  assert_eq!(
    [
      "<tool_call>{\"name\": \"bash\"",
      "<tool_call>{\"name\": \"bash\", \"arguments\": {}</tool_call>",
      "<tool_call>[1]</tool_call>",
      "<tool_call>{\"arguments\": {}}</tool_call>",
      "<tool_call>{\"name\": \"\"}</tool_call>",
      "<tool_call>{\"name\": \"bash\", \"arguments\": [1]}</tool_call>",
      "<tool_call>{\"name\": \"bash\", \"arguments\": \"[1]\"}</tool_call>",
    ]
    .map(scan_broken),
    [
      broken(Markup::Hermes, "the <tool_call> section has no close tag"),
      broken(
        Markup::Hermes,
        &format!("the tool call is not valid JSON: {bad_json}")
      ),
      broken(Markup::Hermes, "the tool call is not a JSON object"),
      broken(Markup::Hermes, "the tool call has no name"),
      broken(Markup::Hermes, "the tool call has no name"),
      broken(
        Markup::Hermes,
        "the tool call arguments are not a JSON object"
      ),
      broken(
        Markup::Hermes,
        "the tool call arguments are not a JSON object"
      ),
    ]
  );
}

#[test]
fn broken_qwen3_calls() {
  assert_eq!(
    [
      "<tool_call><function=bash><parameter=command>ls</parameter></function>",
      "<tool_call><function=bash><parameter=command>ls</parameter></tool_call>",
      "<tool_call><function=><parameter=a>1</parameter></function></tool_call>",
      "<tool_call><function=bash><parameter=command>ls</function></tool_call>",
    ]
    .map(scan_broken),
    [
      broken(Markup::Qwen3, "the <tool_call> section has no close tag"),
      broken(Markup::Qwen3, "the function bash has no close tag"),
      broken(Markup::Qwen3, "the <function=> tag has no name"),
      broken(Markup::Qwen3, "the parameter command has no close tag"),
    ]
  );
}

#[test]
fn broken_qwen_xml_sections() {
  assert_eq!(
    [
      "<tool_calls><read path=\"a\"/>",
      "<tool_calls></tool_calls>",
      "<tool_calls><9x a=\"b\"/></tool_calls>",
      "<tool_calls><read path=a/></tool_calls>",
    ]
    .map(scan_broken),
    [
      broken(Markup::QwenXml, "the <tool_calls> section has no close tag"),
      broken(Markup::QwenXml, "the tool-call section has no call"),
      broken(Markup::QwenXml, "a <tool_calls> element has no tool name"),
      broken(Markup::QwenXml, "the read element has a bad attribute"),
    ]
  );
}

#[test]
fn broken_kimi_sections() {
  assert_eq!(
            [
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>{}<|tool_call_end|>",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_calls_section_end|>",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>{}",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.:0<|tool_call_argument_begin|>{}<|tool_call_end|><|tool_calls_section_end|>",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>[1]<|tool_call_end|><|tool_calls_section_end|>",
                "<|tool_calls_section_begin|><|tool_calls_section_end|>",
            ]
            .map(scan_broken),
            [
                broken(Markup::Kimi, "the Kimi tool-call section has no end token"),
                broken(Markup::Kimi, "a Kimi tool call has no argument token"),
                broken(Markup::Kimi, "the Kimi tool call read has no end token"),
                broken(Markup::Kimi, "a Kimi tool call has no name"),
                broken(Markup::Kimi, "the tool call arguments are not a JSON object"),
                broken(Markup::Kimi, "the tool-call section has no call"),
            ]
        );
}

#[test]
fn broken_dsml_sections() {
  assert_eq!(
            [
                "<｜DSML｜tool_calls><｜DSML｜invoke></｜DSML｜invoke></｜DSML｜tool_calls>",
                "<|DSML|tool_calls><|DSML|invoke name=\"bash\"><|DSML|parameter name=\"command\">ls",
                "<|DSML|tool_calls><|DSML|invoke name=\"bash\"><|DSML|parameter>ls</|DSML|parameter></|DSML|invoke></|DSML|tool_calls>",
                "<|DSML|tool_calls><|DSML|invoke name=\"bash\">",
                "bash\n<｜DSML｜invoke name=\"bash\"><｜DSML｜parameter name=\"command\" string=\"true\">ls</｜DSML｜parameter></｜DSML｜invoke>",
                "<｜DSML｜tool_calls></｜DSML｜tool_calls>",
            ]
            .map(scan_broken),
            [
                broken(Markup::Dsml, "a DSML invoke has no name"),
                broken(Markup::Dsml, "the parameter command has no close tag"),
                broken(Markup::Dsml, "a parameter of bash has no name"),
                broken(Markup::Dsml, "the DSML invoke bash has no close tag"),
                broken(Markup::Dsml, "the DSML tool_calls section has no close tag"),
                broken(Markup::Dsml, "the tool-call section has no call"),
            ]
        );
}
