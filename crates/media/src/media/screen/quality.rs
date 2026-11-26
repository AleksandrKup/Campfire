use anyhow::Result;
use campfire_application::screen_share::ShareResolution;
use moq_video::{Frame, Size};

pub(super) fn encoded_size(resolution: ShareResolution, source: Size) -> Size {
    resolution.maximum_size().map_or(source, |bounds| {
        fit_even_size(source, Size::new(bounds.width, bounds.height))
    })
}

pub(super) fn fit_even_size(source: Size, bounds: Size) -> Size {
    let source_width = u64::from(source.width);
    let source_height = u64::from(source.height);
    let max_width = u64::from(bounds.width).min(source_width);
    let max_height = u64::from(bounds.height).min(source_height);
    let (scale_numerator, scale_denominator) =
        if max_width * source_height <= max_height * source_width {
            (max_width, source_width)
        } else {
            (max_height, source_height)
        };
    let scale = |dimension| {
        let scaled = (u64::from(dimension) * scale_numerator / scale_denominator) as u32;
        scaled.max(2) & !1
    };
    Size::new(scale(source.width), scale(source.height))
}

pub(super) fn resize_frame(frame: Frame, destination: Size) -> Result<Frame> {
    if frame.size() == destination {
        return Ok(frame);
    }
    Ok(frame.resize(destination, &Default::default())?)
}

#[cfg(feature = "test-support")]
pub(crate) mod tests {
    use super::*;

    pub fn original_4k_and_explicit_resolution_limits_use_the_expected_dimensions() {
        let source = Size::new(3840, 2160);
        let expected = [
            source,
            Size::new(2560, 1440),
            Size::new(1920, 1080),
            Size::new(1280, 720),
        ];
        for (resolution, size) in ShareResolution::OPTIONS.into_iter().zip(expected) {
            assert_eq!(encoded_size(resolution, source), size);
        }
    }

    pub fn limits_fit_wide_and_portrait_windows_and_keep_small_windows_at_source_size() {
        let resolution = ShareResolution::FullHd;
        assert_eq!(
            encoded_size(resolution, Size::new(3440, 1440)),
            Size::new(1920, 802)
        );
        assert_eq!(
            encoded_size(resolution, Size::new(1080, 1920)),
            Size::new(606, 1080)
        );
        assert_eq!(
            encoded_size(resolution, Size::new(800, 600)),
            Size::new(800, 600)
        );
    }
}
