use anyhow::Result;
use moq_video::{Frame, Size};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareResolution {
    #[default]
    Original,
    QuadHd,
    FullHd,
    Hd,
}

impl ShareResolution {
    pub const OPTIONS: [Self; 4] = [Self::Original, Self::QuadHd, Self::FullHd, Self::Hd];

    pub fn maximum_size(self) -> Option<Size> {
        match self {
            Self::Original => None,
            Self::QuadHd => Some(Size::new(2560, 1440)),
            Self::FullHd => Some(Size::new(1920, 1080)),
            Self::Hd => Some(Size::new(1280, 720)),
        }
    }

    pub(super) fn encoded_size(self, source: Size) -> Size {
        self.maximum_size()
            .map_or(source, |bounds| fit_even_size(source, bounds))
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct ShareQuality {
    pub encoder: crate::media::video::encoder_options::EncoderMode,
    pub resolution: ShareResolution,
    pub frames_per_second: u32,
    #[serde(default)]
    pub minimum_bitrate_mbps: u32,
    #[serde(rename = "megabits_per_second")]
    pub bitrate_limit_mbps: Option<u32>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_4k_and_explicit_resolution_limits_use_the_expected_dimensions() {
        let source = Size::new(3840, 2160);
        let expected = [
            source,
            Size::new(2560, 1440),
            Size::new(1920, 1080),
            Size::new(1280, 720),
        ];
        for (resolution, size) in ShareResolution::OPTIONS.into_iter().zip(expected) {
            assert_eq!(resolution.encoded_size(source), size);
        }
    }

    #[test]
    fn limits_fit_wide_and_portrait_windows_and_keep_small_windows_at_source_size() {
        let resolution = ShareResolution::FullHd;
        assert_eq!(
            resolution.encoded_size(Size::new(3440, 1440)),
            Size::new(1920, 802)
        );
        assert_eq!(
            resolution.encoded_size(Size::new(1080, 1920)),
            Size::new(606, 1080)
        );
        assert_eq!(
            resolution.encoded_size(Size::new(800, 600)),
            Size::new(800, 600)
        );
    }
}
