//! The color math of the themes (`bend/color.bend`, entry
//! `bend/ffi_color.bend`; `laws/color/`): the xterm-256 index a
//! 256-color terminal paints for a color, whether a color is light (its
//! WCAG relative luminance above one half), and the xterm-256 palette.
//! A color is its `[red, green, blue]` channels.

use std::sync::LazyLock;

use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

/// The xterm-256 index a 256-color terminal paints for `rgb`.
#[must_use]
pub fn to256(rgb: [u8; 3]) -> u8 {
    ask(0, rgb, |r| {
        u8::try_from(r.u32()?).map_err(|_| WireError::Malformed {
            at: 0,
            expected: "an xterm-256 index",
        })
    })
}

/// Whether `rgb` is light: its relative luminance is above one half.
#[must_use]
pub fn light(rgb: [u8; 3]) -> bool {
    // `Reader::bool` is fixed to one reader lifetime; `ask` needs a reader
    // of any lifetime, which only a closure gives.
    #[allow(clippy::redundant_closure_for_method_calls)]
    ask(1, rgb, |r| r.bool())
}

/// The xterm-256 palette, read once from the core.
static PALETTE: LazyLock<[[u8; 3]; 256]> = LazyLock::new(|| {
    Entry::Color.evaluate(Writer::new().tag(2), |r| {
        if r.count()? != 256 {
            return Err(WireError::Malformed {
                at: 0,
                expected: "the 256 colors of the palette",
            });
        }
        let mut colors = [[0; 3]; 256];
        for color in &mut colors {
            *color = get_rgb(r)?;
        }
        Ok(colors)
    })
});

/// The color of xterm-256 index `index`: the ANSI-16 table, the 6x6x6
/// cube, then the 24-step gray ramp.
#[must_use]
pub fn ansi256(index: u8) -> [u8; 3] {
    PALETTE[usize::from(index)]
}

/// A color the reply holds: three channels of at most 255.
pub(crate) fn get_rgb(r: &mut Reader<'_>) -> Result<[u8; 3], WireError> {
    let mut channel = || {
        let c = r.u32()?;
        u8::try_from(c).map_err(|_| WireError::Malformed {
            at: 0,
            expected: "a channel of at most 255",
        })
    };
    Ok([channel()?, channel()?, channel()?])
}

/// Both color questions send a singleton list and expect one answer.
fn ask<T>(
    tag: u32,
    [red, green, blue]: [u8; 3],
    item: impl FnOnce(&mut Reader<'_>) -> Result<T, WireError>,
) -> T {
    let mut w = Writer::new();
    w.tag(tag)
        .count(1)
        .u32(red.into())
        .u32(green.into())
        .u32(blue.into());
    Entry::Color.evaluate(&mut w, |r| {
        if r.count()? != 1 {
            return Err(WireError::Malformed {
                at: 0,
                expected: "an answer per color",
            });
        }
        item(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The core is reached: red quantizes to the cube's red, white is
    /// light, index 1 is the ANSI-16 maroon.
    #[test]
    fn the_core_answers() {
        assert_eq!(
            (to256([255, 0, 0]), light([255, 255, 255]), ansi256(1)),
            (196, true, [128, 0, 0])
        );
    }
}
