#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::struct_excessive_bools, clippy::fn_params_excessive_bools)]
#![allow(clippy::large_futures)]
#![allow(clippy::unnecessary_wraps)]

use eukhe_tui::session::{parse_jsonl, JsonlSessionStream, SessionStream};
use eukhe_tui::theme::{ColorMode, Theme};
use eukhe_tui::view::AgentView;

fn tiny_png_base64() -> String {
  use base64::Engine;
  let mut bytes = vec![0x89, b'P', b'N', b'G'];
  bytes.extend(vec![0u8; 12]);
  bytes.extend(64u32.to_be_bytes());
  bytes.extend(32u32.to_be_bytes());
  base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn frame_text(session: &str, width: u16, height: u16, show_images: bool) -> Vec<String> {
  let entries = parse_jsonl(session).expect("session parses");
  let mut stream = JsonlSessionStream::from_entries(entries);
  let mut view = AgentView::new(Theme::builtin("forge", ColorMode::TrueColor));
  view.show_images = show_images;
  while let eukhe_tui::session::SessionEvent::Item(item) = stream.poll().expect("poll") {
    view.push(item);
  }
  eukhe_tui::app::render_frame_text(&mut view, width, height)
}

fn session_with_image(png: &str, with_text_prompt: bool) -> String {
  let prompt = if with_text_prompt {
    r#"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"what is in this shot"}],"timestamp":1}}
"#
  } else {
    r#"{"type":"message","message":{"role":"user","content":[{"type":"image","data":"QQ==","mimeType":"image/png"}],"timestamp":1}}
"#
  };
  format!(
    r#"{prompt}{{"type":"message","message":{{"role":"assistant","content":[{{"type":"toolCall","id":"toolu_1","name":"vision","arguments":{{}}}}],"timestamp":2}}}}
{{"type":"message","message":{{"role":"toolResult","toolCallId":"toolu_1","toolName":"vision","content":[{{"type":"text","text":"inspected the frame"}},{{"type":"image","data":"{png}","mimeType":"image/png"}}],"isError":false,"timestamp":3}}}}"#
  )
}

#[test]
fn replayed_image_blocks_render_placeholder_rows() {
  let png = tiny_png_base64();
  let session = session_with_image(&png, /* with_text_prompt */ false);
  let rows = frame_text(&session, 100, 30, /* show_images */ true);
  let flat = rows.join("\n");
  assert!(flat.contains("[image]"), "image-only user row: {flat}");
  assert!(
    flat.contains("\n      [image/png - 64x32]"),
    "image metadata row: {flat}"
  );
}

#[test]
fn replayed_images_hidden_setting_swaps_the_placeholder_form() {
  let png = tiny_png_base64();
  let session = session_with_image(&png, /* with_text_prompt */ true);
  let rows = frame_text(&session, 100, 30, /* show_images */ false);
  let flat = rows.join("\n");
  assert!(flat.contains("[Image: [image/png]]"), "got: {flat}");
  assert!(!flat.contains("`- [image/png"), "got: {flat}");
}

#[test]
fn collapsed_python_exposes_attachments_but_never_interprets_a_saved_path() {
  let session = session_with_image(&tiny_png_base64(), true)
    .replace("\"vision\"", "\"python\"")
    .replace(
      "\"arguments\":{}",
      r#""arguments":{"code":"frame.save('compare-night.jpg')"}"#,
    );
  let shown = frame_text(&session, 100, 30, true).join("\n");
  assert!(shown.contains("[image/png - 64x32]"), "{shown}");
  assert!(!shown.contains("\x1b_G"));
  let hidden = frame_text(&session, 100, 30, false).join("\n");
  assert!(!hidden.contains("64x32"));
  let save = session.replace("\"type\":\"image\"", "\"type\":\"text\"");
  assert!(!frame_text(&save, 100, 30, true)
    .join("\n")
    .contains("64x32"));
}
