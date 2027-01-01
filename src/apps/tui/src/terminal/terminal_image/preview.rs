use crate::preferences::theme::Color;
use crate::render::style::{Modifier, Style};
use crate::{Line, Span};
use base64::{engine::general_purpose::STANDARD, Engine};
use eukhe_theme::Rgb;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::Cursor;
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

const MAX_BASE64: usize = 4 << 20;
const MAX_EDGE: usize = 4096;
const MAX_PIXELS: usize = 4 << 20;
const MAX_PREVIEWS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
  Kitty,
  Iterm,
  Cells,
}

fn protocol(term: &str, program: &str, multiplexed: bool) -> Option<Protocol> {
  if term == "dumb" {
    return None;
  }
  if multiplexed || term.starts_with("tmux") || term.starts_with("screen") {
    return Some(Protocol::Cells);
  }
  if matches!(term, "xterm-kitty" | "xterm-ghostty" | "wezterm")
    || matches!(program, "ghostty" | "WezTerm" | "kitty")
  {
    return Some(Protocol::Kitty);
  }
  if program == "iTerm.app" {
    return Some(Protocol::Iterm);
  }
  Some(Protocol::Cells)
}

#[derive(Default)]
pub(crate) struct Previews {
  protocol: Option<Protocol>,
  recent: RefCell<VecDeque<Cached>>,
}

struct Cached {
  data: String,
  mime: String,
  bounds: (usize, usize),
  rows: Vec<Line>,
}

impl Previews {
  pub(crate) fn enable(&mut self) {
    self.protocol = protocol(
      &std::env::var("TERM").unwrap_or_default(),
      &std::env::var("TERM_PROGRAM").unwrap_or_default(),
      std::env::var_os("TMUX").is_some() || std::env::var_os("STY").is_some(),
    );
    self.clear();
  }

  pub(crate) fn clear(&mut self) {
    self.recent.get_mut().clear();
  }

  pub(crate) fn append<'a>(
    &self,
    rows: &mut Vec<Line>,
    blocks: impl Iterator<Item = &'a Value>,
    width: usize,
    height: u16,
  ) {
    let Some(protocol) = self.protocol else {
      return;
    };
    let bounds = (
      width.saturating_sub(1).min(160),
      usize::from(height / 2).min(36),
    );
    if bounds.0 == 0 || bounds.1 == 0 {
      return;
    }
    let mut recent = self.recent.borrow_mut();
    for block in blocks.take(MAX_PREVIEWS) {
      let (Some(data), Some(mime)) = (block["data"].as_str(), block["mimeType"].as_str()) else {
        continue;
      };
      if data.is_empty() || data.len() > MAX_BASE64 || !matches!(mime, "image/jpeg" | "image/png") {
        continue;
      }
      if let Some(hit) = recent
        .iter()
        .find(|item| item.bounds == bounds && item.mime == mime && item.data == data)
      {
        rows.extend_from_slice(&hit.rows);
        continue;
      }
      let preview = render(protocol, data, mime, bounds).unwrap_or_default();
      rows.extend_from_slice(&preview);
      if recent.len() == MAX_PREVIEWS {
        recent.pop_front();
      }
      recent.push_back(Cached {
        data: data.to_owned(),
        mime: mime.to_owned(),
        bounds,
        rows: preview,
      });
    }
  }
}

struct Raster {
  width: usize,
  height: usize,
  rgb: Vec<u8>,
}

fn dimensions(width: usize, height: usize) -> Option<(usize, usize)> {
  ((1..=MAX_EDGE).contains(&width)
    && (1..=MAX_EDGE).contains(&height)
    && width * height <= MAX_PIXELS)
    .then_some((width, height))
}

fn jpeg(bytes: &[u8]) -> Option<Raster> {
  let options = DecoderOptions::default()
    .set_max_width(MAX_EDGE)
    .set_max_height(MAX_EDGE)
    .jpeg_set_out_colorspace(ColorSpace::RGB)
    .set_strict_mode(true);
  let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
  decoder.decode_headers().ok()?;
  let info = decoder.info()?;
  let (width, height) = dimensions(usize::from(info.width), usize::from(info.height))?;
  let rgb = decoder.decode().ok()?;
  (rgb.len() == width * height * 3).then_some(Raster { width, height, rgb })
}

fn png(bytes: &[u8]) -> Option<Raster> {
  let mut decoder = png::Decoder::new(Cursor::new(bytes));
  decoder.set_transformations(png::Transformations::normalize_to_color8());
  decoder.set_limits(png::Limits { bytes: 32 << 20 });
  let mut reader = decoder.read_info().ok()?;
  let info = reader.info();
  let (width, height) = dimensions(
    usize::try_from(info.width).ok()?,
    usize::try_from(info.height).ok()?,
  )?;
  let mut pixels = vec![0; reader.output_buffer_size()?];
  let frame = reader.next_frame(&mut pixels).ok()?;
  let mut rgb = Vec::with_capacity(width * height * 3);
  for pixel in pixels[..frame.buffer_size()].chunks_exact(frame.color_type.samples()) {
    match pixel {
      [v] | [v, _] => rgb.extend_from_slice(&[*v; 3]),
      [r, g, b] | [r, g, b, _] => rgb.extend_from_slice(&[*r, *g, *b]),
      _ => return None,
    }
  }
  (rgb.len() == width * height * 3).then_some(Raster { width, height, rgb })
}

impl Raster {
  fn cells(&self, columns: usize, rows: usize) -> Vec<Line> {
    let color = |x: usize, y: usize| {
      let index = 3 * ((y * self.height / (2 * rows)) * self.width + x * self.width / columns);
      Color::rgb(Rgb::new(
        self.rgb[index],
        self.rgb[index + 1],
        self.rgb[index + 2],
      ))
    };
    (0..rows)
      .map(|row| {
        (0..columns)
          .map(|x| {
            Span::styled(
              "▀",
              Style::new().fg(color(x, row * 2)).bg(color(x, row * 2 + 1)),
            )
          })
          .collect()
      })
      .collect()
  }

  fn encoded_png(&self) -> Option<String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(
      &mut out,
      u32::try_from(self.width).ok()?,
      u32::try_from(self.height).ok()?,
    );
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&self.rgb).ok()?;
    writer.finish().ok()?;
    (out.len() <= MAX_BASE64 / 4 * 3).then(|| STANDARD.encode(&out))
  }
}

fn render(
  protocol: Protocol,
  data: &str,
  mime: &str,
  (max_cols, max_rows): (usize, usize),
) -> Option<Vec<Line>> {
  let bytes = STANDARD.decode(data).ok()?;
  let image = match mime {
    "image/jpeg" => jpeg(&bytes)?,
    "image/png" => png(&bytes)?,
    _ => return None,
  };
  let cols = max_cols
    .min((max_rows * 2 * image.width / image.height).max(1))
    .min(image.width);
  let rows = (cols * image.height)
    .div_ceil(2 * image.width)
    .min(max_rows);
  let payload = match protocol {
    Protocol::Cells => return Some(image.cells(cols, rows)),
    Protocol::Kitty => {
      let converted;
      let data = if mime == "image/jpeg" {
        let Some(png) = image.encoded_png() else {
          return Some(image.cells(cols, rows));
        };
        converted = png;
        &converted
      } else {
        data
      };
      kitty(data, cols, rows)?
    }
    Protocol::Iterm => format!(
      "\x1b7{}inline=1;width={cols};height={rows};preserveAspectRatio=1:{data}\x07\x1b8",
      super::ITERM2_PREFIX
    ),
  };
  let marker = Style::new().add_modifier(Modifier::IMAGE);
  let mut lines = vec![vec![Span::styled("", marker)]; rows - 1];
  lines.push(vec![Span::styled(payload, marker)]);
  lines.first_mut()?.first_mut()?.style = marker.add_modifier(Modifier::IMAGE_START);
  Some(lines)
}

fn kitty(data: &str, cols: usize, rows: usize) -> Option<String> {
  let mut out = String::with_capacity(data.len());
  let mut chunks = data.as_bytes().chunks(4096).peekable();
  let mut header = format!("a=T,f=100,t=d,C=1,c={cols},r={rows},");
  while let Some(chunk) = chunks.next() {
    let more = u8::from(chunks.peek().is_some());
    write!(
      out,
      "{}{header}q=2,m={more};{}\x1b\\",
      super::KITTY_PREFIX,
      std::str::from_utf8(chunk).ok()?
    )
    .ok()?;
    header.clear();
  }
  Some(out)
}

#[cfg(test)]
mod tests;
