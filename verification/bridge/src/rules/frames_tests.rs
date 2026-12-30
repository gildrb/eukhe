use super::{admit, Id, Length, Typed, Verdict};

#[test]
fn the_codec_carries_each_frame_through_the_core() {
  assert_eq!(
    [
      admit(100, Id::Fresh, Length::Bytes(100), Typed::Served),
      admit(100, Id::Seen, Length::Bytes(10), Typed::Served),
      admit(100, Id::Fresh, Length::PastLimit, Typed::Unnamed),
      admit(100, Id::Fresh, Length::Bytes(10), Typed::Unnamed),
      admit(100, Id::Fresh, Length::Bytes(10), Typed::NotServed),
    ],
    [
      Verdict::Serve,
      Verdict::Duplicate,
      Verdict::Oversize,
      Verdict::Kindless,
      Verdict::NotServed,
    ]
  );
}
