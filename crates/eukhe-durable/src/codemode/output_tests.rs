use std::sync::{Mutex, PoisonError};

use eukhe_chord::json::to_json;
use serde_json::json;

use super::*;
use crate::codemode::types::CodemodeStoreWrites;
use crate::env::FileErrorCode;
use crate::harness::types::OutputRetain;

/// Whether the fake's writes succeed.
#[derive(Clone, Copy)]
enum Writes {
  Succeed,
  Fail,
}

struct FakeFiles {
  writes: Mutex<Vec<(String, Vec<u8>)>>,
  outcome: Writes,
}

impl FakeFiles {
  fn new(outcome: Writes) -> Self {
    Self {
      writes: Mutex::new(Vec::new()),
      outcome,
    }
  }

  fn written(&self) -> Vec<(String, Vec<u8>)> {
    self
      .writes
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }
}

impl OutputFiles for FakeFiles {
  fn write(
    &self,
    name: &str,
    data: &[u8],
  ) -> impl Future<Output = Result<String, OutputWriteError>> + Send {
    self
      .writes
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push((name.to_owned(), data.to_vec()));
    let result = match self.outcome {
      Writes::Succeed => Ok(format!("/tmp/out/{name}")),
      Writes::Fail => Err(OutputWriteError::File {
        source: FileError::new(FileErrorCode::Unknown, "disk full", None),
      }),
    };
    std::future::ready(result)
  }
}

const LIMITS: OutputLimits = OutputLimits {
  max_bytes: 50 * 1024,
  max_lines: 2000,
  retain: OutputRetain::Head,
};

fn options(calls: &[CodemodeNestedCall]) -> FormatOptions<'_> {
  FormatOptions {
    generated_images: 0,
    wall_ms: 1234.0,
    max_output_tokens: DEFAULT_MAX_OUTPUT_TOKENS,
    calls,
    limits: LIMITS,
    tokenizer: Tokenizer::unknown_model(),
  }
}

fn completed(value: Option<serde_json::Value>, output: Vec<CodemodeOutputItem>) -> CodemodeResult {
  CodemodeResult {
    ending: CodemodeEnding::Completed {
      value: value.map(|value| to_json(&value).expect("JSON value")),
      store_writes: CodemodeStoreWrites::default(),
    },
    output,
    during: None,
  }
}

fn failed(error: CodemodeError, output: Vec<CodemodeOutputItem>) -> CodemodeResult {
  CodemodeResult {
    ending: CodemodeEnding::Failed(error),
    output,
    during: None,
  }
}

fn script(text: &str) -> CodemodeOutputItem {
  CodemodeOutputItem::Text {
    text: text.to_owned(),
    origin: TextOrigin::Script,
  }
}

fn console(text: &str) -> CodemodeOutputItem {
  CodemodeOutputItem::Text {
    text: text.to_owned(),
    origin: TextOrigin::Console,
  }
}

fn image(data: &str, mime_type: &str) -> CodemodeOutputItem {
  CodemodeOutputItem::Image {
    data: data.to_owned(),
    mime_type: mime_type.to_owned(),
  }
}

fn text(text: &str) -> UserContentBlock {
  UserContentBlock::Text(TextContent::new(text))
}

fn image_block(data: &str, mime_type: &str) -> UserContentBlock {
  UserContentBlock::Image(ImageContent {
    data: data.to_owned(),
    mime_type: mime_type.to_owned(),
  })
}

const COMPLETED: &str = "Script completed\nWall time 1.2 seconds\nOutput:\n";
const FAILED: &str = "Script failed\nWall time 1.2 seconds\nOutput:\n";

#[tokio::test]
async fn marks_several_text_items_and_collects_console_lines() {
  let files = FakeFiles::new(Writes::Succeed);
  let result = completed(
    Some(json!({"x": 1})),
    vec![script("a"), console("log1"), script("b"), console("log2")],
  );
  assert_eq!(
            format_result(&result, options(&[]), &files).await,
            FormattedResult {
                content: vec![
                    text(COMPLETED),
                    text("==> text 1/3 <==\na\n==> text 2/3 <==\nb\n==> text 3/3 <==\n{\"x\":1}\n<console_output>\nlog1\nlog2\n</console_output>"),
                ],
                full_output_path: None,
            }
        );
  assert_eq!(files.written(), Vec::new());
}

#[tokio::test]
async fn single_text_has_no_marker_and_keeps_its_newline() {
  let files = FakeFiles::new(Writes::Succeed);
  let result = completed(Some(json!("line\n")), vec![console("c")]);
  assert_eq!(
    format_result(&result, options(&[]), &files).await,
    FormattedResult {
      content: vec![
        text(COMPLETED),
        text("line\n<console_output>\nc\n</console_output>")
      ],
      full_output_path: None,
    }
  );
}

#[tokio::test]
async fn exit_without_output_is_the_header() {
  let files = FakeFiles::new(Writes::Succeed);
  assert_eq!(
    format_result(&completed(None, Vec::new()), options(&[]), &files).await,
    FormattedResult {
      content: vec![text(COMPLETED)],
      full_output_path: None
    }
  );
}

#[tokio::test]
async fn truncates_to_the_token_budget_and_spills_the_text() {
  let files = FakeFiles::new(Writes::Succeed);
  let result = completed(None, vec![script(&" the".repeat(10))]);
  let options = FormatOptions {
    max_output_tokens: 4,
    ..options(&[])
  };
  // Each ` the` is one token: two at each end, six cut.
  assert_eq!(
            format_result(&result, options, &files).await,
            FormattedResult {
                content: vec![
                    text(COMPLETED),
                    text("Warning: truncated output (original token count: 10)\nTotal output lines: 1\n\n the the…6 tokens truncated… the the\n\n[Full output: /tmp/out/output.txt (read with offset/limit)]"),
                ],
                full_output_path: Some("/tmp/out/output.txt".to_owned()),
            }
        );
  assert_eq!(
    files.written(),
    vec![("output.txt".to_owned(), " the".repeat(10).into_bytes())]
  );
}

#[tokio::test]
async fn truncates_to_the_line_limit_and_reports_a_failed_spill() {
  let files = FakeFiles::new(Writes::Fail);
  let result = completed(
    Some(json!("1\n2\n3\n4\n5")),
    vec![image("AAEC", "image/gif")],
  );
  let options = FormatOptions {
    limits: OutputLimits {
      max_bytes: 50 * 1024,
      max_lines: 104,
      retain: OutputRetain::Head,
    },
    ..options(&[])
  };
  assert_eq!(
            format_result(&result, options, &files).await,
            FormattedResult {
                content: vec![
                    text(COMPLETED),
                    text("Warning: truncated output (original token count: 9)\nTotal output lines: 5\n\n1\n2…3 tokens truncated…4\n5\n\n[Could not save the full output: disk full]\n[Image (image/gif, 3 bytes) could not be saved: disk full]"),
                    image_block("AAEC", "image/gif"),
                ],
                full_output_path: None,
            }
        );
  assert_eq!(
    files.written(),
    vec![
      ("output.txt".to_owned(), b"1\n2\n3\n4\n5".to_vec()),
      ("image-1.gif".to_owned(), vec![0, 1, 2]),
    ]
  );
}

#[tokio::test]
async fn saves_each_image_once_and_labels_it() {
  let files = FakeFiles::new(Writes::Succeed);
  let result = completed(
    None,
    vec![
      image("aGVsbG8=", "image/png"),
      script("t"),
      image("aGVsbG8=", "image/png"),
      image("AAEC", "image/bmp"),
    ],
  );
  assert_eq!(
    format_result(&result, options(&[]), &files).await,
    FormattedResult {
      content: vec![
        text(COMPLETED),
        text("[Image saved to /tmp/out/image-1.png (image/png, 5 bytes)]"),
        image_block("aGVsbG8=", "image/png"),
        text("t\n[Image saved to /tmp/out/image-1.png (image/png, 5 bytes)]"),
        image_block("aGVsbG8=", "image/png"),
        text("[Image saved to /tmp/out/image-2.bin (image/bmp, 3 bytes)]"),
        image_block("AAEC", "image/bmp"),
      ],
      full_output_path: None,
    }
  );
  assert_eq!(
    files.written(),
    vec![
      ("image-1.png".to_owned(), b"hello".to_vec()),
      ("image-2.bin".to_owned(), vec![0, 1, 2]),
    ]
  );
}

#[tokio::test]
async fn script_error_without_calls() {
  let files = FakeFiles::new(Writes::Succeed);
  let error = CodemodeError {
    kind: CodemodeErrorKind::Script,
    name: None,
    message: "boom".to_owned(),
    stack: None,
  };
  assert_eq!(
    format_result(
      &failed(error, vec![script("partial")]),
      options(&[]),
      &files
    )
    .await,
    FormattedResult {
      content: vec![
        text(FAILED),
        text("partial\nScript error:\nError: boom\n\nNo tool calls were made."),
      ],
      full_output_path: None,
    }
  );
}

#[tokio::test]
async fn errors_list_the_calls_made() {
  let files = FakeFiles::new(Writes::Succeed);
  let call = |id, name: &str, status| CodemodeNestedCall {
    id,
    name: name.to_owned(),
    args: "{}".to_owned(),
    status,
    duration_ms: None,
    error: None,
  };
  let calls = [
    call(1, "read", CodemodeCallStatus::Ok),
    call(2, "write", CodemodeCallStatus::Cancelled),
  ];
  let timeout = CodemodeError {
    kind: CodemodeErrorKind::Timeout,
    name: None,
    message: "60000 ms".to_owned(),
    stack: None,
  };
  assert_eq!(
            format_result(&failed(timeout, Vec::new()), options(&calls), &files).await,
            FormattedResult {
                content: vec![
                    text(FAILED),
                    text("Script error:\nScript timed out: 60000 ms\n\nTool calls made before the failure (they are not undone): read (ok), write (cancelled)"),
                ],
                full_output_path: None,
            }
        );
  let thrown = CodemodeError {
    kind: CodemodeErrorKind::Script,
    name: Some("TypeError".to_owned()),
    message: "x".to_owned(),
    stack: Some("TypeError: x\n    at <eval>".to_owned()),
  };
  assert_eq!(
            format_result(&failed(thrown, Vec::new()), options(&calls[..1]), &files).await,
            FormattedResult {
                content: vec![
                    text(FAILED),
                    text("Script error:\nTypeError: x\n    at <eval>\n\nTool calls made before the failure (they are not undone): read (ok)"),
                ],
                full_output_path: None,
            }
        );
  let sandbox = CodemodeError {
    kind: CodemodeErrorKind::Sandbox,
    name: Some("Ignored".to_owned()),
    message: "VM gone".to_owned(),
    stack: None,
  };
  assert_eq!(
    format_result(&failed(sandbox, Vec::new()), options(&[]), &files).await,
    FormattedResult {
      content: vec![
        text(FAILED),
        text("Script error:\nScript sandbox failed: VM gone\n\nNo tool calls were made."),
      ],
      full_output_path: None,
    }
  );
}

#[tokio::test]
async fn notes_generated_images_the_script_did_not_show() {
  let files = FakeFiles::new(Writes::Succeed);
  let two = FormatOptions {
    generated_images: 2,
    ..options(&[])
  };
  assert_eq!(
            format_result(&completed(None, Vec::new()), two, &files).await,
            FormattedResult {
                content: vec![
                    text(COMPLETED),
                    text("Note: models.generateImages() returned 2 images that the script did not show. Show each image block of result.output with image(block)."),
                ],
                full_output_path: None,
            }
        );
  let shown = completed(None, vec![image("AAEC", "image/gif")]);
  let one = FormatOptions {
    generated_images: 1,
    ..options(&[])
  };
  assert_eq!(
    format_result(&shown, one, &files).await,
    FormattedResult {
      content: vec![
        text(COMPLETED),
        text("[Image saved to /tmp/out/image-1.gif (image/gif, 3 bytes)]"),
        image_block("AAEC", "image/gif"),
      ],
      full_output_path: None,
    }
  );
}

#[test]
fn to_fixed_rounds_ties_up() {
  let formatted: Vec<String> = [0.25, 1.05, 0.0, 12.34, 0.04]
    .into_iter()
    .map(to_fixed_1)
    .collect();
  assert_eq!(formatted, vec!["0.3", "1.1", "0.0", "12.3", "0.0"]);
}

#[test]
fn js_slice_handles_negative_bounds() {
  assert_eq!(js_slice(5, 0, Some(2)), 0..2);
  assert_eq!(js_slice(5, -2, None), 3..5);
  assert_eq!(js_slice(5, 0, Some(-1)), 0..4);
  assert_eq!(js_slice(5, 0, None), 0..5);
  assert_eq!(js_slice(2, -7, Some(9)), 0..2);
}
