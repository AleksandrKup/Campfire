//! Browser-safe chat links, YouTube previews and the native player boundary.
use super::ImagePixels;
use crate::profile::Language;
use std::{fmt, future::Future, pin::Pin, sync::Arc};
use url::Url;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebLink(Url);

impl WebLink {
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 2048
            || text
                .chars()
                .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
        {
            return None;
        }
        let (scheme, _) = text.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        let url = Url::parse(text).ok()?;
        (url.has_host() && url.username().is_empty() && url.password().is_none())
            .then_some(Self(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn youtube_id(&self) -> Option<VideoId> {
        if self.0.port().is_some() {
            return None;
        }
        let video = match (self.0.host_str()?, self.0.path()) {
            ("youtube.com" | "www.youtube.com" | "m.youtube.com", "/watch") => {
                self.0.query_pairs().find(|(key, _)| key == "v")?.1
            }
            ("youtu.be", path) => path.strip_prefix('/')?.into(),
            ("youtube.com" | "www.youtube.com" | "m.youtube.com", path) => path
                .strip_prefix("/shorts/")
                .or_else(|| path.strip_prefix("/live/"))
                .or_else(|| path.strip_prefix("/embed/"))?
                .into(),
            _ => return None,
        };
        VideoId::parse(&video)
    }
}

/// YouTube's eleven ASCII identifier characters, suitable for the fixed embed URL.
#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub struct VideoId([u8; 11]);
impl VideoId {
    fn parse(text: &str) -> Option<Self> {
        let id = text.as_bytes().try_into().ok()?;
        text.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            .then_some(Self(id))
    }
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("validated ASCII video ID")
    }
}

#[derive(Debug, Clone)]
pub struct VideoPreview {
    pub title: String,
    pub channel: String,
    pub cover: Option<ImagePixels>,
}

#[derive(Debug, Clone, Copy)]
pub enum WebError {
    Browser,
    Preview,
    Player,
}
pub type WebTask<T> = Pin<Box<dyn Future<Output = Result<T, WebError>> + Send>>;

pub trait ChatWeb: Send + Sync {
    fn open_link(&self, link: WebLink) -> WebTask<()>;
    fn preview(&self, video: VideoId) -> WebTask<VideoPreview>;
    fn prepare_player(&self, video: VideoId, language: Language) -> WebTask<Arc<dyn PlayerPage>>;
}

/// Location allocated by the renderer in physical pixels, relative to the parent window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlayerBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlayerLayout {
    Embedded,
    SeparateWindow,
}

/// Bind and show the page on the window thread. Drop the player before closing its parent.
pub trait PlayerPage: fmt::Debug + Send + Sync {
    fn bind(&self, owner: raw_window_handle::WindowHandle<'_>) -> Result<PlayerLayout, WebError>;
    fn show(self: Arc<Self>, bounds: PlayerBounds) -> Result<Box<dyn PlayingVideo>, WebError>;
}
/// Only thread-safe player status may be read away from the window thread.
/// Backends that have to pump native window events keep using poll.
pub type PlayerProbe = Arc<dyn Fn() -> Result<bool, WebError> + Send + Sync>;

pub trait PlayingVideo {
    fn background_probe(&self) -> Option<PlayerProbe> {
        None
    }
    fn place(&self, bounds: PlayerBounds) -> Result<(), WebError>;
    fn poll(&mut self) -> Result<bool, WebError>;
}
