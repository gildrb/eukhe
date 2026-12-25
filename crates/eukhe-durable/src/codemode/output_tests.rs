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

fn script(text: &str) -> CodemodeOutputItem {
  CodemodeOutputItem::Text {
    text: text.to_owned(),
    origin: TextOrigin::Script,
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
