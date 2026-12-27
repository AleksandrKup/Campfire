//! Browser and native player adapters. Each player owns its private loopback server.
use anyhow::Result;
use campfire_application::{
    chat::web::{
        ChatWeb, PlayerBounds, PlayerLayout, PlayerPage, PlayingVideo, VideoId, VideoPreview,
        WebError, WebLink, WebTask,
    },
    profile::Language,
};
use std::{
    net::Ipv4Addr,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
    time::timeout,
};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;
#[cfg(target_os = "linux")]
use self::linux as native;
#[cfg(windows)]
use self::windows as native;

pub struct DesktopChatWeb {
    profile: PathBuf,
}
impl DesktopChatWeb {
    pub fn new(profile: PathBuf) -> Self {
        Self { profile }
    }
}

impl ChatWeb for DesktopChatWeb {
    fn preview(&self, video: VideoId) -> WebTask<VideoPreview> {
        Box::pin(campfire_infrastructure::youtube_preview::fetch(video))
    }
    fn open_link(&self, link: WebLink) -> WebTask<()> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                #[cfg(windows)]
                {
                    windows::open_link(link)
                }
                #[cfg(target_os = "linux")]
                {
                    linux::open_link(link)
                }
            })
            .await
            .map_err(|_| WebError::Browser)?
            .map_err(|_| WebError::Browser)
        })
    }
    fn prepare_player(&self, video: VideoId, language: Language) -> WebTask<Arc<dyn PlayerPage>> {
        let profile = self.profile.clone();
        Box::pin(async move {
            let (url, server) = serve_player(video, language)
                .await
                .map_err(|_| WebError::Player)?;
            Ok(Arc::new(Page {
                url,
                profile,
                server,
                parent: OnceLock::new(),
            }) as Arc<dyn PlayerPage>)
        })
    }
}

struct Page {
    url: String,
    profile: PathBuf,
    server: JoinHandle<()>,
    parent: OnceLock<native::Parent>,
}
impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YouTube player page")
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl PlayerPage for Page {
    fn bind(&self, owner: raw_window_handle::WindowHandle<'_>) -> Result<PlayerLayout, WebError> {
        let (parent, layout) = native::Parent::bind(owner).map_err(|_| WebError::Player)?;
        self.parent.set(parent).map_err(|_| WebError::Player)?;
        Ok(layout)
    }

    fn show(self: Arc<Self>, bounds: PlayerBounds) -> Result<Box<dyn PlayingVideo>, WebError> {
        self.create(bounds)
            .map(|player| Box::new(player) as Box<dyn PlayingVideo>)
            .inspect_err(|error| eprintln!("YouTube player: {error}"))
            .map_err(|_| WebError::Player)
    }
}
impl Page {
    fn create(self: Arc<Self>, bounds: PlayerBounds) -> Result<Player> {
        let parent = *self
            .parent
            .get()
            .ok_or_else(|| anyhow::anyhow!("Missing player parent"))?;
        let host = native::Host::new(parent)?;
        let mut context = wry::WebContext::new(Some(self.profile.join("YouTubePlayer")));
        let failed = Arc::new(AtomicBool::new(false));
        let failure_signal = failed.clone();
        #[cfg(test)]
        let playing = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let playing_signal = playing.clone();
        let allowed_page = self.url.clone();
        let ipc_source = self.url.clone();
        let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
            .with_incognito(true)
            .with_autoplay(true)
            .with_navigation_handler(move |url| {
                url == "about:blank"
                    || url == allowed_page
                    || url.starts_with("https://www.youtube-nocookie.com/embed/")
                    || url.starts_with("https://www.youtube.com/embed/")
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_ipc_handler(move |request| {
                if request.uri().to_string() != ipc_source {
                    return;
                }
                #[cfg(test)]
                if request.body() == "playing" {
                    playing_signal.store(true, Ordering::Relaxed);
                }
                if request.body().starts_with("unavailable:") {
                    failure_signal.store(true, Ordering::Relaxed);
                }
            });
        let webview = host.show(builder.with_bounds(webview_bounds(bounds)), &self.url)?;
        Ok(Player {
            webview,
            host,
            failed,
            #[cfg(test)]
            playing,
            _page: self,
        })
    }
}
struct Player {
    // Destroy the WebView before the window that hosts it and the page it loaded.
    webview: wry::WebView,
    host: native::Host,
    failed: Arc<AtomicBool>,
    #[cfg(test)]
    playing: Arc<AtomicBool>,
    _page: Arc<Page>,
}
fn webview_bounds(bounds: PlayerBounds) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(bounds.x, bounds.y).into(),
        size: wry::dpi::PhysicalSize::new(bounds.width, bounds.height).into(),
    }
}

impl PlayingVideo for Player {
    #[cfg(windows)]
    fn background_probe(&self) -> Option<campfire_application::chat::web::PlayerProbe> {
        // Copy only the parent window ID and error flag, never the WebView.
        let host = self.host;
        let failed = self.failed.clone();
        Some(Arc::new(move || playback_status(&host, &failed)))
    }

    fn place(&self, bounds: PlayerBounds) -> Result<(), WebError> {
        self.webview
            .set_bounds(webview_bounds(bounds))
            .map_err(|_| WebError::Player)
    }
    fn poll(&mut self) -> Result<bool, WebError> {
        playback_status(&self.host, &self.failed)
    }
}

fn playback_status(host: &native::Host, failed: &AtomicBool) -> Result<bool, WebError> {
    let open = host.poll().map_err(|_| WebError::Player)?;
    if failed.load(Ordering::Relaxed) {
        return Err(WebError::Player);
    }
    Ok(open)
}

async fn serve_player(video: VideoId, language: Language) -> Result<(String, JoinHandle<()>)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let path = format!("/play/{:032x}", rand::random::<u128>());
    let address = listener.local_addr()?;
    let url = format!("http://{address}{path}");
    let page = include_str!("player.html")
        .replace("VIDEO_ID", video.as_str())
        .replace("PLAYER_LANGUAGE", language.code())
        .replace("TEST_PLAYBACK", if cfg!(test) { "true" } else { "false" });
    let task = tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let page_request = async {
                let mut client = BufReader::new(client);
                let mut request = String::new();
                (&mut client).take(2048).read_line(&mut request).await?;
                if request
                    .split_ascii_whitespace()
                    .take(2)
                    .eq(["GET", path.as_str()])
                {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nReferrer-Policy: strict-origin-when-cross-origin\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                        page.len()
                    );
                    client.write_all(header.as_bytes()).await?;
                    client.write_all(page.as_bytes()).await?;
                } else {
                    client.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
                }
                Ok::<_, std::io::Error>(())
            };
            let _ = timeout(Duration::from_secs(2), page_request).await;
        }
    });
    Ok((url, task))
}

#[cfg(test)]
mod tests;
