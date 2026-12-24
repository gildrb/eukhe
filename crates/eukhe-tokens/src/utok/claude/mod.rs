mod constants;
mod engine;
mod normalize;

use std::sync::LazyLock;

use engine::VocabCore;
use normalize::{FrameParams, nfc_units, raw_head_space_units, stream_norm, trim_end_ws};

use crate::utok::utf::Unit;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Family {
  V3,
  V47,
  V5,
  V5Sonnet,
}

static CORE_V3: LazyLock<VocabCore> = LazyLock::new(|| {
  let raw = zstd::decode_all(&include_bytes!("../../../data/ctok_v3.bin.zst")[..])
    .expect("utoken: ctok v3 zstd decode failed");
  VocabCore::parse(&raw)
});

static CORE_V47: LazyLock<VocabCore> = LazyLock::new(|| {
  let raw = zstd::decode_all(&include_bytes!("../../../data/ctok_v4_7.bin.zst")[..])
    .expect("utoken: ctok v4.7 zstd decode failed");
  VocabCore::parse(&raw)
});

impl Family {
  fn frame(self) -> (&'static VocabCore, FrameParams) {
    let core: &VocabCore = match self {
      Self::V3 => &CORE_V3,
      Self::V47 | Self::V5 | Self::V5Sonnet => &CORE_V47,
    };
    let mut p = core.frame_params();
    if matches!(self, Self::V5 | Self::V5Sonnet) {
      p.message_overhead = 6;
      p.frame_bow = false;
      p.appended_newlines = (self == Self::V5Sonnet).then_some(0);
    }
    (core, p)
  }
}

pub(crate) fn content_token_count<U: Unit>(units: &[U], family: Family) -> u32 {
  let (core, p) = family.frame();
  let head_space = raw_head_space_units(units);
  let mut tiler = core.tiler();
  let mut tile = |body: &str| {
    stream_norm(body, &p, head_space, |chunk| tiler.push(chunk));
    tiler.finish()
  };
  if let Some(appended) = p.appended_newlines {
    let norm = nfc_units(units, p.fold_quotes);
    let body = norm.trim_end_matches('\n');
    tile(body) + core.ladder_tail_cost(norm.len() - body.len(), appended)
  } else {
    tile(&nfc_units(trim_end_ws(units), p.fold_quotes))
  }
}

#[cfg_attr(not(test), allow(dead_code, reason = "used only by fixture tests"))]
pub(crate) fn message_token_count<U: Unit>(units: &[U], family: Family) -> u32 {
  content_token_count(units, family) + family.frame().1.message_overhead
}

#[cfg(test)]
mod tests {
  use serde::Deserialize;

  use super::{Family, content_token_count, message_token_count};

  #[derive(Deserialize)]
  struct Fixture {
    text: String,
    v3: u32,
    v4_7: u32,
    v5: u32,
  }

  fn fixtures() -> Vec<Fixture> {
    serde_json::from_str(include_str!("testdata/fixtures.json")).expect("fixtures parse")
  }

  #[test]
  fn matches_reference_counts() {
    let mut checked = 0usize;
    for f in fixtures() {
      for (family, want) in [
        (Family::V3, f.v3),
        (Family::V47, f.v4_7),
        (Family::V5, f.v5),
      ] {
        let got = message_token_count(f.text.as_bytes(), family);
        assert_eq!(got, want, "family {family:?} text {:?}", f.text);
        checked += 1;
      }
    }
    assert!(
      checked >= 250,
      "fixture corpus unexpectedly small: {checked}"
    );
  }

  #[test]
  fn matches_live_sonnet5_counts() {
    #[derive(Deserialize)]
    struct LiveRow {
      text: String,
      count: u32,
    }
    let rows: Vec<LiveRow> =
      serde_json::from_str(include_str!("testdata/sonnet5_live.json")).expect("rows parse");
    assert!(
      rows.len() >= 50,
      "live corpus unexpectedly small: {}",
      rows.len()
    );
    for row in rows {
      assert_eq!(
        message_token_count(row.text.as_bytes(), Family::V5Sonnet),
        row.count,
        "text {:?}",
        row.text
      );
    }
  }

  #[test]
  fn content_count_is_message_minus_frame() {
    assert_eq!(content_token_count(b"", Family::V5), 0);
    for (family, overhead) in [
      (Family::V3, 7),
      (Family::V47, 11),
      (Family::V5, 6),
      (Family::V5Sonnet, 6),
    ] {
      let text = "hello, world";
      assert_eq!(
        message_token_count(text.as_bytes(), family),
        content_token_count(text.as_bytes(), family) + overhead,
      );
    }
  }

  #[test]
  fn marker_lookalikes_count_as_text() {
    let rows: &[(&str, [u32; 4])] = &[
      ("a\u{fdd0}b", [12, 16, 11, 11]),
      ("a\u{fdd1}b", [12, 16, 11, 11]),
      ("\u{fdd4}WORD", [13, 18, 12, 12]),
      ("\u{fdd0}\u{fdd1}\u{fdd2}\u{fdd3}\u{fdd4}", [23, 27, 21, 21]),
      ("hello \u{fdd0}world\u{fdd1} bye", [18, 24, 19, 19]),
      ("a\u{e000}b\u{e004}c", [8, 13, 8, 8]),
      ("\u{e000}\u{e001}\u{e002}", [8, 12, 6, 6]),
      ("a\u{01}\u{08}b\u{7f}c", [8, 13, 8, 8]),
      ("a\0b", [9, 13, 8, 8]),
    ];
    for (text, want) in rows {
      let families = [Family::V3, Family::V47, Family::V5, Family::V5Sonnet];
      for (family, &expected) in families.into_iter().zip(want) {
        assert_eq!(
          message_token_count(text.as_bytes(), family),
          expected,
          "family {family:?} text {text:?}"
        );
      }
    }
  }

  #[test]
  fn utf16_and_utf32_flavor_parity() {
    let families = [Family::V3, Family::V47, Family::V5, Family::V5Sonnet];
    for f in fixtures() {
      let u16s: Vec<u16> = f.text.encode_utf16().collect();
      let u32s: Vec<u32> = f.text.chars().map(u32::from).collect();
      for family in families {
        let want = content_token_count(f.text.as_bytes(), family);
        assert_eq!(
          content_token_count(&u16s, family),
          want,
          "utf16 family {family:?} text {:?}",
          f.text
        );
        assert_eq!(
          content_token_count(&u32s, family),
          want,
          "utf32 family {family:?} text {:?}",
          f.text
        );
      }
    }
  }
}
