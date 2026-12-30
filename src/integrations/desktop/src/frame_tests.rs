use std::num::NonZeroU32;

use super::*;
use crate::types::{Focus, Pid};

fn window(x: i32, y: i32, width: u32, height: u32) -> Window {
  Window {
    id: WindowId::new("4"),
    title: String::new(),
    app: "App".to_owned(),
    pid: Some(Pid(1)),
    bounds: GlobalRect {
      x,
      y,
      width,
      height,
    },
    focus: Focus::Unfocused,
  }
}

fn caps(width: u32, height: u32) -> ImageCaps {
  ImageCaps {
    max_width: NonZeroU32::new(width).unwrap_or(NonZeroU32::MIN),
    max_height: NonZeroU32::new(height).unwrap_or(NonZeroU32::MIN),
  }
}

fn size(width: u32, height: u32) -> PixelSize {
  PixelSize { width, height }
}

/// A 2x window capture of an 800x600 window, scaled into 1280x896.
fn frame() -> FrameGeometry {
  let window = window(100, 50, 800, 600);
  FrameGeometry::new(
    &window,
    window.bounds,
    capped(size(1600, 1200), caps(1280, 896)),
  )
}

#[test]
fn captures_shrink_into_the_caps_keeping_their_ratio() {
  assert_eq!(frame().size, size(1195, 896));
  assert_eq!(capped(size(4000, 100), caps(1280, 896)), size(1280, 32));
  assert_eq!(capped(size(640, 480), caps(1280, 896)), size(640, 480));
}

#[test]
fn frame_pixels_map_to_global_points_of_the_window_where_it_is_now() {
  let frame = frame();
  let point = |x, y| FramePoint { x, y };
  let at = |point: GlobalPoint| (point.x.round(), point.y.round());
  assert_eq!(
    frame
      .map_point(point(597.5, 448.0), &window(100, 50, 800, 600))
      .map(at),
    Ok((500.0, 350.0))
  );
  assert_eq!(
    frame
      .map_point(point(0.0, 0.0), &window(300, 70, 800, 600))
      .map(at),
    Ok((300.0, 70.0))
  );
}

#[test]
fn points_outside_the_frame_or_on_a_resized_window_are_refused() {
  let frame = frame();
  let current = window(100, 50, 800, 600);
  for x in [-1.0, 1195.0, f64::NAN] {
    assert!(matches!(
      frame.map_point(FramePoint { x, y: 1.0 }, &current),
      Err(FrameError::Outside { .. })
    ));
  }
  assert_eq!(
    frame.map_point(FramePoint { x: 1.0, y: 1.0 }, &window(100, 50, 801, 600)),
    Err(FrameError::Resized {
      window: WindowId::new("4")
    })
  );
}

#[test]
fn a_part_capture_maps_from_its_own_origin() {
  let window = window(-200, 0, 800, 600);
  let shows = GlobalRect {
    x: 0,
    y: 0,
    width: 600,
    height: 600,
  };
  let frame = FrameGeometry::new(&window, shows, size(600, 600));
  assert_eq!(
    frame
      .map_point(FramePoint { x: 10.0, y: 20.0 }, &window)
      .map(|point| (point.x.round(), point.y.round())),
    Ok((10.0, 20.0))
  );
}

#[test]
fn downscaling_averages_each_box() {
  let image = Rgba::new(size(2, 1), vec![0, 0, 0, 255, 200, 100, 50, 255])
    .unwrap_or_else(|error| panic!("{error}"));
  let small = image.downscale(size(1, 1));
  assert_eq!(small.data, [100, 50, 25, 255]);
  assert!(Rgba::new(size(2, 2), vec![0; 4]).is_err());
}
