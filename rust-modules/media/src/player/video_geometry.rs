//! Picture geometry for overlays, independent of the subtitle's authoring resolution.
//! The ACB sourceInfo supplies the decoded raster and pixel aspect ratio; the dev
//! TV's 1440x1080 capture proves that its full-panel window pillarboxes that picture.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewport {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aspect(u32, u32);

impl Aspect {
    pub fn from_raster(width: i32, height: i32) -> Option<Self> {
        (width > 0 && height > 0).then_some(Self(width as u32, height as u32))
    }

    /// The shape a raster is shown at when its pixels are not square. `None` for square pixels, for
    /// an unknown shape, and within 5% of square, which is an encoder's rounding (Plex draws the
    /// line there too): the raster itself is the shape then.
    pub fn from_pixels(width: i32, height: i32, pixel: (i32, i32)) -> Option<Self> {
        let positive = |n: i32| u64::try_from(n).ok().filter(|&n| n > 0);
        let (w, h) = (positive(width)?, positive(height)?);
        let (pw, ph) = (positive(pixel.0)?, positive(pixel.1)?);
        if pw.abs_diff(ph) * 20 <= ph {
            return None;
        }
        Self::reduced(w.checked_mul(pw)?, h.checked_mul(ph)?)
    }

    fn reduced(num: u64, den: u64) -> Option<Self> {
        let (mut a, mut b) = (num, den);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Some(Self(u32::try_from(num / a).ok()?, u32::try_from(den / a).ok()?))
    }

    pub fn ratio(self) -> (u32, u32) {
        (self.0, self.1)
    }

    pub fn pack(self) -> u64 {
        (u64::from(self.0) << 32) | u64::from(self.1)
    }

    pub fn unpack(value: u64) -> Option<Self> {
        let aspect = Self((value >> 32) as u32, value as u32);
        (aspect.0 != 0 && aspect.1 != 0).then_some(aspect)
    }

    pub fn fit(self, width: i32, height: i32) -> Viewport {
        let (w, h) = (i64::from(width.max(1)), i64::from(height.max(1)));
        let (num, den) = (i64::from(self.0), i64::from(self.1));
        let (w, h) = if w * den > h * num {
            (((h * num + den / 2) / den).clamp(1, w), h)
        } else {
            (w, ((w * den + num / 2) / num).clamp(1, h))
        };
        Viewport {
            x: (width - w as i32) / 2,
            y: (height - h as i32) / 2,
            width: w as i32,
            height: h as i32,
        }
    }
}

/// The canvas of a picture subtitle that never declared one.
pub const DEFAULT_SUBTITLE_CANVAS: (i32, i32) = (1920, 1080);

/// Where a picture subtitle's canvas lands on a `width`×`height` screen: as large as fits, centred,
/// in its own shape. A movie of that shape is fitted to the same place. One cropped out of it keeps
/// the bars its subtitles may be drawn in, and none of the canvas is off the screen.
///
/// A DVD canvas is 4:3 or 16:9 and does not say which, so it takes the one nearer to `picture`.
pub fn subtitle_canvas(cw: i32, ch: i32, picture: Viewport, width: i32, height: i32) -> Viewport {
    let aspect = match (cw, ch) {
        // 1.54 is halfway between the two, as a ratio.
        (704 | 720, 480 | 576) if picture.width * 100 < picture.height * 154 => Aspect(4, 3),
        (704 | 720, 480 | 576) => Aspect(16, 9),
        _ => Aspect(cw.max(1) as u32, ch.max(1) as u32),
    };
    aspect.fit(width, height)
}

/// Parse only the sourceInfo video object, never a similarly named nested field.
/// Observed on the TV as `video:{width,height,pixelAspectRatio:{width,height}}`.
/// This runs only on metadata callbacks, not on the frame/position callback path.
pub(super) fn source_aspect(bytes: &[u8]) -> Option<Aspect> {
    let root: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let video = root.get("video")?;
    let positive = |v: &serde_json::Value| v.as_u64().filter(|&n| n > 0 && n <= 65_536);
    let w = positive(video.get("width")?)?;
    let h = positive(video.get("height")?)?;
    let (pw, ph) = match video.get("pixelAspectRatio") {
        Some(par) => (positive(par.get("width")?)?, positive(par.get("height")?)?),
        None => (1, 1),
    };
    Aspect::reduced(w * pw, h * ph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_fit_covers_pillarbox_letterbox_and_anamorphic_sources() {
        let fit = |json: &[u8]| source_aspect(json).unwrap().fit(1920, 1080);
        assert_eq!(fit(br#"{"video":{"width":1440,"height":1080,"pixelAspectRatio":{"width":1,"height":1}}}"#),
            Viewport { x: 240, y: 0, width: 1440, height: 1080 });
        assert_eq!(
            fit(br#"{"video":{"width":1920,"height":800}}"#),
            Viewport {
                x: 0,
                y: 140,
                width: 1920,
                height: 800
            }
        );
        assert_eq!(fit(br#"{"video":{"width":720,"height":576,"pixelAspectRatio":{"width":64,"height":45}}}"#),
            Viewport { x: 0, y: 0, width: 1920, height: 1080 });
        assert_eq!(
            Aspect::from_raster(3840, 2160).unwrap().fit(1920, 1080),
            Viewport {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080
            }
        );
    }

    #[test]
    fn a_file_with_non_square_pixels_is_shown_at_its_display_shape() {
        let fit = |w, h, pixel| Aspect::from_pixels(w, h, pixel).unwrap().fit(1920, 1080);
        let four_three = Viewport { x: 240, y: 0, width: 1440, height: 1080 };
        assert_eq!(fit(720, 576, (16, 15)), four_three);
        assert_eq!(fit(720, 480, (8, 9)), four_three);
        assert_eq!(fit(720, 576, (64, 45)), Viewport { x: 0, y: 0, width: 1920, height: 1080 });
        for pixel in [(1, 1), (0, 1), (1, 0), (80, 81), (41, 40), (2002, 2025)] {
            assert_eq!(Aspect::from_pixels(1920, 1080, pixel), None, "{pixel:?}");
        }
    }

    #[test]
    fn missing_or_invalid_geometry_does_not_publish_an_aspect() {
        for value in [
            br#"{}"#.as_slice(),
            br#"{"video":{"width":0,"height":1080}}"#,
            br#"{"video":{"width":1920,"height":1080,"pixelAspectRatio":{"width":0,"height":1}}}"#,
            br#"{"video":{"width":-1,"height":1080}}"#,
            br#"{"video":{"width":4294967295,"height":1080}}"#,
        ] {
            assert_eq!(source_aspect(value), None);
        }
        assert_eq!(Aspect::unpack(0), None);
        let aspect = source_aspect(br#"{"video":{"width":1440,"height":1080}}"#).unwrap();
        assert_eq!(Aspect::unpack(aspect.pack()), Some(aspect));
    }
}
