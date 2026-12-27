#[cfg(windows)]
use crate::media::codec_process::{NativePicture, OwnedPicture};
use anyhow::Result;
use moq_video::{Color, I420, Surface};
use std::borrow::Cow;

pub enum Picture {
    Local(Surface),
    #[cfg(windows)]
    Imported(OwnedPicture, Option<Color>),
}
impl Picture {
    pub fn width(&self) -> u32 {
        match self {
            Self::Local(s) => s.width(),
            #[cfg(windows)]
            Self::Imported(s, _) => s.width(),
        }
    }
    pub fn height(&self) -> u32 {
        match self {
            Self::Local(s) => s.height(),
            #[cfg(windows)]
            Self::Imported(s, _) => s.height(),
        }
    }
    pub fn color(&self) -> Option<Color> {
        match self {
            Self::Local(s) => s.color(),
            #[cfg(windows)]
            Self::Imported(_, c) => *c,
        }
    }
    #[cfg(windows)]
    pub fn native(&self) -> Option<&dyn NativePicture> {
        match self {
            Self::Local(Surface::Texture(s)) => Some(s),
            #[cfg(windows)]
            Self::Imported(s, _) => Some(s),
            _ => None,
        }
    }
    /// Converting a native picture can wait for GPU readback. Run off the UI thread.
    pub fn to_rgba(&self) -> Result<moq_video::convert::Rgba> {
        Ok(match self {
            Self::Local(surface) => surface.to_rgba(&Default::default())?,
            #[cfg(windows)]
            Self::Imported(..) => {
                Surface::I420(self.to_i420()?.into_owned()).to_rgba(&Default::default())?
            }
        })
    }

    pub(crate) fn to_i420(&self) -> Result<Cow<'_, I420>> {
        Ok(match self {
            Self::Local(s) => s.to_i420()?,
            #[cfg(windows)]
            Self::Imported(s, color) => {
                let p = s.download()?;
                Cow::Owned(if let Some(c) = color {
                    p.with_color(*c)
                } else {
                    p
                })
            }
        })
    }
}
