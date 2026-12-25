use super::ffi::capture::{self, CaptureFailure};
use super::ffi::quartz;
use super::windows;
use crate::error::{Error, Permission, Refusal};
use crate::frame::{Capture, Rgba};
use crate::geometry::PixelSize;
use crate::types::Window;

pub(super) fn window(window: &Window) -> Result<Capture, Error> {
  if !quartz::screen_capture_access() {
    return Err(Error::Refused(Refusal::NotPermitted {
      permission: Permission::ScreenRecording,
    }));
  }
  let Some(id) = windows::server_id(window) else {
    return Err(::core::convert::Into::into({
      Error::Refused(Refusal::Capture {
        detail: format!("window {} has no window number", window.id).into(),
      })
    }));
  };
  let image = capture::window(id).map_err(|failure| {
    Error::Refused(Refusal::Capture {
      detail: match failure {
        CaptureFailure::NotListed => {
          format!("ScreenCaptureKit does not list window {id}; it may be off screen").into()
        }
        CaptureFailure::Convert => "the captured image could not be read".into(),
        CaptureFailure::Failed(detail) => detail.into(),
        CaptureFailure::Timeout => "ScreenCaptureKit did not answer in time".into(),
      },
    })
  })?;
  let size = PixelSize {
    width: image.width,
    height: image.height,
  };
  Ok(Capture {
    image: Rgba::new(size, unpremultiply(image.rgba))?,
    shows: window.bounds,
  })
}

/// Straight alpha from Quartz's premultiplied pixels, as PNG stores them.
fn unpremultiply(mut rgba: Vec<u8>) -> Vec<u8> {
  for pixel in rgba.as_chunks_mut::<4>().0 {
    let alpha = u16::from(pixel[3]);
    if alpha == 0 || alpha == 255 {
      continue;
    }
    for channel in &mut pixel[..3] {
      let straight = (u16::from(*channel) * 255 + alpha / 2) / alpha;
      *channel = u8::try_from(straight).unwrap_or(u8::MAX);
    }
  }
  rgba
}

#[cfg(test)]
#[path = "capture_tests.rs"]
mod tests;
