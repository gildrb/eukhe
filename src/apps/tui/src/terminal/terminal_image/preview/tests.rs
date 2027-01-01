use super::*;
use crate::session::{parse_jsonl, JsonlSessionStream, SessionEvent, SessionStream};
use crate::terminal::inline_term::{live_area_lock, InlineFrame, InlineTerminal, Painted};
use crate::theme::{ColorMode, Theme};
use crate::view::AgentView;
use serde_json::json;

const JPEG: &str = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAIBAQEBAQIBAQECAgICAgQDAgICAgUEBAMEBgUGBgYFBgYGBwkIBgcJBwYGCAsICQoKCgoKBggLDAsKDAkKCgr/2wBDAQICAgICAgUDAwUKBwYHCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgoKCgr/wAARCAAQACADAREAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAj/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFwEBAQEBAAAAAAAAAAAAAAAAAAoICf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/AIvZTd/AAAEhqqE14AAD/9k=";

fn terminal_output(
  name: &str,
  protocol: Protocol,
  show: bool,
  blocks: &[Value],
) -> anyhow::Result<String> {
  let _lock = live_area_lock();
  let messages = [
    json!({"role":"assistant","content":[{"type":"toolCall","id":"shot","name":name,"arguments":{"code":"print(await attach_image.run('compare-night.jpg'))"}}],"timestamp":1}),
    json!({"role":"toolResult","toolCallId":"shot","toolName":name,"content":blocks,"isError":false,"timestamp":2})
  ].map(|message| json!({"type":"message","message":message}).to_string()).join("\n");
  let mut stream = JsonlSessionStream::from_entries(parse_jsonl(&messages)?);
  let mut view = AgentView::new(Theme::builtin("forge", ColorMode::TrueColor));
  view.set_terminal_rows(32);
  view.show_images = show;
  view.previews.protocol = Some(protocol);
  while let SessionEvent::Item(item) = stream.poll()? {
    view.push(item);
  }
  let mut term = InlineTerminal::new(96, 32);
  let mut bytes = Vec::new();
  for _ in 0..2 {
    let frame = view.compose(96, 32);
    let result = term.paint(
      &mut bytes,
      InlineFrame {
        history: &frame.history,
        live: &frame.live,
        cursor: frame.cursor,
      },
    )?;
    assert!(!matches!(result, Painted::Rejected(_)), "{result:?}");
  }
  Ok(String::from_utf8(bytes)?)
}

fn block(mime: &str, data: &str) -> Value {
  json!({"type":"image","data":data,"mimeType":mime})
}

#[test]
fn collapsed_python_jpeg_paints_real_pixels_once() -> anyhow::Result<()> {
  let image = block("image/jpeg", JPEG);
  let output = terminal_output(
    "python",
    Protocol::Kitty,
    true,
    std::slice::from_ref(&image),
  )?;
  let mut chunks = output.split("\x1b_G").skip(1);
  let chunk = chunks
    .next()
    .ok_or_else(|| anyhow::anyhow!("no graphic: {output:?}"))?;
  let (command, body) = chunk
    .split_once(';')
    .ok_or_else(|| anyhow::anyhow!("no payload"))?;
  assert_eq!(command, "a=T,f=100,t=d,C=1,c=32,r=8,q=2,m=0");
  let (data, tail) = body
    .split_once("\x1b\\")
    .ok_or_else(|| anyhow::anyhow!("no terminator"))?;
  assert!(chunks.next().is_none());
  assert!(output.contains("\x1b[7A\x1b_G"));
  assert!(tail.starts_with("\x1b[7B"));
  let pixels = png(&STANDARD.decode(data)?).ok_or_else(|| anyhow::anyhow!("invalid PNG"))?;
  assert_eq!((pixels.width, pixels.height), (32, 16));
  assert!(pixels.rgb[0] > 240 && pixels.rgb[2] < 10);
  assert!(pixels.rgb[32 * 15 * 3 + 2] > 240 && pixels.rgb[32 * 15 * 3] < 10);
  let hidden = terminal_output("python", Protocol::Kitty, false, &[image])?;
  assert!(!hidden.contains("\x1b_G"));
  Ok(())
}

#[test]
fn generic_png_chunks_round_trip_without_duplicate_transfers() -> anyhow::Result<()> {
  let rgb: Vec<u8> = (0_u32..(80 * 40))
    .flat_map(|i| {
      let [a, b, c, _] = i.wrapping_mul(2_654_435_761).to_be_bytes();
      [a, b, c]
    })
    .collect();
  let data = Raster {
    width: 80,
    height: 40,
    rgb,
  }
  .encoded_png()
  .ok_or_else(|| anyhow::anyhow!("PNG encoding"))?;
  assert!(data.len() > 4096);
  let out = terminal_output(
    "vision",
    Protocol::Kitty,
    true,
    &[block("image/png", &data)],
  )?;
  let mut rebuilt = String::new();
  for chunk in out.split("\x1b_G").skip(1) {
    let (header, bytes) = chunk
      .split_once(';')
      .ok_or_else(|| anyhow::anyhow!("no payload"))?;
    let part = bytes
      .split_once("\x1b\\")
      .ok_or_else(|| anyhow::anyhow!("no terminator"))?
      .0;
    assert!(part.len() <= 4096);
    rebuilt.push_str(part);
    assert!(header.ends_with(if rebuilt.len() == data.len() {
      "m=0"
    } else {
      "m=1"
    }));
  }
  assert_eq!(rebuilt, data);
  Ok(())
}

#[test]
fn remote_protocols_handle_hidden_clipped_and_invalid_images() -> anyhow::Result<()> {
  assert!(matches!(
    protocol("xterm-ghostty", "", false),
    Some(Protocol::Kitty)
  ));
  assert!(matches!(
    protocol("xterm-kitty", "", true),
    Some(Protocol::Cells)
  ));
  assert!(matches!(
    protocol("xterm-256color", "", false),
    Some(Protocol::Cells)
  ));
  assert!(protocol("dumb", "", false).is_none());
  let image = block("image/jpeg", JPEG);
  let output = terminal_output(
    "python",
    Protocol::Iterm,
    true,
    &[image.clone(), image.clone()],
  )?;
  assert_eq!(output.matches("\x1b]1337;File=inline=1").count(), 2);
  assert_eq!(output.matches(JPEG).count(), 2);
  let text = terminal_output("python", Protocol::Cells, true, &[image])?;
  assert!(text.contains('▀') && text.contains("38;2;") && !text.contains(JPEG));
  let bad = terminal_output(
    "python",
    Protocol::Kitty,
    true,
    &[
      block("image/png", ""),
      block("image/png", JPEG),
      block("image/jpeg", &format!("{JPEG}\x1b]52;c;QQ==\x07")),
      block("image/png", &"a".repeat(MAX_BASE64 + 1)),
    ],
  )?;
  assert!(!bad.contains("\x1b_G") && !bad.contains("\x1b]52;"));
  let rows = render(Protocol::Kitty, JPEG, "image/jpeg", (40, 8))
    .ok_or_else(|| anyhow::anyhow!("no rows"))?;
  let _lock = live_area_lock();
  let mut term = InlineTerminal::new(40, 5);
  let mut out = Vec::new();
  let painted = term.paint(
    &mut out,
    InlineFrame {
      history: &[],
      live: &rows,
      cursor: None,
    },
  )?;
  assert!(!matches!(painted, Painted::Rejected(_)));
  assert!(!String::from_utf8(out)?.contains("\x1b_G"));
  Ok(())
}
