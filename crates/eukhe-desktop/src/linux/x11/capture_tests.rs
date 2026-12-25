use super::*;

const BGRX: PixelFormat = PixelFormat {
  order: ImageOrder::LSB_FIRST,
  red: 0x00ff_0000,
  green: 0x0000_ff00,
  blue: 0x0000_00ff,
  alpha: Alpha::Opaque,
};

#[test]
fn little_endian_bgrx_reads_as_opaque_rgba() {
  let size = PixelSize {
    width: 2,
    height: 1,
  };
  let data = [0x30, 0x20, 0x10, 0x00, 0xff, 0x00, 0x00, 0x99];
  assert_eq!(
    to_rgba(&data, BGRX, size),
    Some(vec![0x10, 0x20, 0x30, 0xff, 0x00, 0x00, 0xff, 0xff])
  );
  assert_eq!(to_rgba(&data[..4], BGRX, size), None);
}

#[test]
fn premultiplied_alpha_is_undone() {
  let argb = PixelFormat {
    alpha: Alpha::Premultiplied(0xff00_0000),
    ..BGRX
  };
  let size = PixelSize {
    width: 1,
    height: 1,
  };
  // Half-transparent white, premultiplied: 0x80 in every channel.
  assert_eq!(
    to_rgba(&[0x80, 0x80, 0x80, 0x80], argb, size),
    Some(vec![0xff, 0xff, 0xff, 0x80])
  );
}

#[test]
fn a_window_partly_off_screen_is_cut_to_it() {
  let screen = GlobalRect {
    x: 0,
    y: 0,
    width: 100,
    height: 100,
  };
  let window = GlobalRect {
    x: -10,
    y: 90,
    width: 50,
    height: 50,
  };
  assert_eq!(
    intersect(window, screen),
    Some(GlobalRect {
      x: 0,
      y: 90,
      width: 40,
      height: 10
    })
  );
  let away = GlobalRect { x: 200, ..window };
  assert_eq!(intersect(away, screen), None);
}
