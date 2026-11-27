use super::super::youtube_route::YoutubeRoute;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use std::{
    net::Ipv4Addr,
    path::Path,
    sync::{
        Arc,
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

pub(super) struct BrowserRuntime {
    route: Option<YoutubeRoute>,
    runtime: tokio::runtime::Runtime,
}

impl BrowserRuntime {
    fn new() -> Result<Self> {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let route = runtime.block_on(YoutubeRoute::start())?;
        Ok(Self { route, runtime })
    }
}

pub(super) struct PlayerView {
    webview: wry::WebView,
    #[cfg(target_os = "linux")]
    window: Option<gtk::Window>,
    server: JoinHandle<()>,
    failed: Arc<AtomicBool>,
    #[cfg(test)]
    playback_status: Arc<std::sync::atomic::AtomicU32>,
    #[cfg(target_os = "linux")]
    closed: Arc<AtomicBool>,
    bounds: (egui::Rect, f32),
}

impl Drop for PlayerView {
    fn drop(&mut self) {
        self.server.abort();
        #[cfg(target_os = "linux")]
        if let Some(window) = &self.window {
            use gtk::prelude::GtkWindowExt;
            window.close();
        }
    }
}

impl PlayerView {
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    pub(super) fn place(&mut self, context: &egui::Context, rect: egui::Rect) -> Result<()> {
        let bounds = (rect, context.pixels_per_point());
        if self.bounds != bounds {
            #[cfg(windows)]
            self.webview.set_bounds(native_bounds(bounds))?;
            #[cfg(target_os = "linux")]
            if self.window.is_none() {
                self.webview.set_bounds(native_bounds(bounds))?;
            }
            self.bounds = bounds;
        }
        #[cfg(target_os = "linux")]
        context.request_repaint_after(Duration::from_millis(16));
        Ok(())
    }
}

fn native_bounds((rect, scale): (egui::Rect, f32)) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(
            (rect.left() * scale).round() as i32,
            (rect.top() * scale).round() as i32,
        )
        .into(),
        size: wry::dpi::PhysicalSize::new(
            (rect.width() * scale).round() as u32,
            (rect.height() * scale).round() as u32,
        )
        .into(),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn pump() {
    if gtk::is_initialized_main_thread() {
        for _ in 0..32 {
            if !gtk::events_pending() {
                break;
            }
            gtk::main_iteration_do(false);
        }
    }
}

pub(super) fn start(
    browser: &mut Option<BrowserRuntime>,
    profile: &Path,
    frame: &eframe::Frame,
    context: &egui::Context,
    rectangle: egui::Rect,
    video_id: &str,
) -> Result<PlayerView> {
    #[cfg(target_os = "linux")]
    gtk::init()?;
    if browser.is_none() {
        *browser = Some(BrowserRuntime::new()?);
    }
    let browser = browser.as_ref().context("YouTube browser runtime")?;
    let (url, server) = browser.runtime.block_on(serve_player(video_id))?;
    let failed = Arc::new(AtomicBool::new(false));
    let failure_signal = failed.clone();
    #[cfg(test)]
    let playback_status = Arc::new(std::sync::atomic::AtomicU32::new(u32::MAX));
    #[cfg(test)]
    let test_signal = playback_status.clone();
    let context_to_repaint = context.clone();
    let expected_source = url.clone();
    let allowed_page = url.clone();
    let bounds = (rectangle, context.pixels_per_point());
    let mut web_context = wry::WebContext::new(Some(profile.join("YouTubePlayer")));
    let builder = wry::WebViewBuilder::new_with_web_context(&mut web_context)
        .with_incognito(true)
        .with_autoplay(true)
        .with_bounds(native_bounds(bounds))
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
            if request.uri().to_string() != expected_source {
                return;
            }
            if let Some(code) = request.body().strip_prefix("unavailable:") {
                let _ = code;
                #[cfg(test)]
                test_signal.store(code.parse().unwrap_or(0), Ordering::Relaxed);
                failure_signal.store(true, Ordering::Relaxed);
                context_to_repaint.request_repaint();
            }
            #[cfg(test)]
            if request.body() == "playing" {
                test_signal.store(u32::MAX - 1, Ordering::Relaxed);
                context_to_repaint.request_repaint();
            }
        });
    let cancel = server.abort_handle();
    let create = || -> Result<PlayerView> {
        #[cfg(windows)]
        let webview = windows_view(builder.with_url(url), frame, browser.route.as_ref())?;
        #[cfg(target_os = "linux")]
        let (webview, window, closed) = linux_view(builder, frame, &url, browser.route.as_ref())?;
        #[cfg(target_os = "linux")]
        context.request_repaint_after(Duration::from_millis(16));
        Ok(PlayerView {
            webview,
            #[cfg(target_os = "linux")]
            window,
            server,
            failed,
            #[cfg(test)]
            playback_status,
            #[cfg(target_os = "linux")]
            closed,
            bounds,
        })
    };
    let result = create();
    if result.is_err() {
        cancel.abort();
    }
    result
}

#[cfg(target_os = "linux")]
fn linux_view(
    builder: wry::WebViewBuilder<'_>,
    frame: &eframe::Frame,
    url: &str,
    route: Option<&YoutubeRoute>,
) -> Result<(wry::WebView, Option<gtk::Window>, Arc<AtomicBool>)> {
    use gtk::prelude::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use webkit2gtk::{
        NetworkProxyMode, NetworkProxySettings, SettingsExt, WebContextExt, WebViewExt,
        WebsiteDataManagerExt,
    };
    use wry::{WebViewBuilderExtUnix, WebViewExtUnix};
    let closed = Arc::new(AtomicBool::new(false));
    let (webview, window) = if matches!(
        frame.window_handle()?.as_raw(),
        RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)
    ) {
        (builder.build_as_child(frame)?, None)
    } else {
        // Winit's Wayland surface cannot contain a GTK child surface.
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Campfire · YouTube");
        window.set_default_size(780, 440);
        let close_signal = closed.clone();
        window.connect_destroy(move |_| close_signal.store(true, Ordering::Relaxed));
        (builder.build_gtk(&window)?, Some(window))
    };
    let native = webview.webview();
    if let Some(settings) = WebViewExt::settings(&native) {
        settings.set_enable_webrtc(false);
        settings.set_enable_media_stream(false);
    }
    if let Some(route) = route {
        let manager = native
            .context()
            .and_then(|context| context.website_data_manager())
            .context("WebKit proxy configuration is unavailable")?;
        let proxy = route.proxy_url();
        let mut settings = NetworkProxySettings::new(Some(&proxy), &["127.0.0.1"]);
        manager.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut settings));
    }
    webview.load_url(url)?;
    if let Some(window) = &window {
        window.show_all();
    }
    Ok((webview, window, closed))
}

#[cfg(windows)]
fn windows_view(
    builder: wry::WebViewBuilder<'_>,
    frame: &eframe::Frame,
    route: Option<&YoutubeRoute>,
) -> Result<wry::WebView> {
    use wry::WebViewBuilderExtWindows;
    let builder = match route {
        Some(route) => builder.with_additional_browser_args(format!(
            "--proxy-server={} --disable-quic --force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-background-networking --autoplay-policy=no-user-gesture-required",
            route.proxy_url(),
        )),
        None => builder,
    };
    Ok(builder.build_as_child(frame)?)
}

async fn serve_player(video_id: &str) -> Result<(String, JoinHandle<()>)> {
    ensure!(
        video_id.len() == 11
            && video_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "Invalid YouTube ID"
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let path = format!("/play/{:032x}", rand::random::<u128>());
    let address = listener.local_addr()?;
    let url = format!("http://{address}{path}");
    let page = include_str!("player.html")
        .replace("VIDEO_ID", video_id)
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
#[tokio::test]
async fn player_page_is_local_and_serves_only_the_selected_video() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    assert!(serve_player("invalid").await.is_err());
    let (page, worker) = serve_player("M7lc1UVf-VE").await?;
    let client = reqwest::Client::builder().no_proxy().build()?;
    let response = client.get(&page).send().await?.error_for_status()?;
    assert_eq!(
        response.headers()["referrer-policy"],
        "strict-origin-when-cross-origin"
    );
    let body = response.text().await?;
    assert!(body.contains("https://www.youtube-nocookie.com/embed/M7lc1UVf-VE"));
    assert!(body.contains("onError"));
    let unrelated = reqwest::Url::parse(&page)?.join("/other")?;
    assert_eq!(client.get(unrelated).send().await?.status(), 404);
    worker.abort();
    Ok(())
}

#[cfg(test)]
#[test]
#[ignore = "Opens a local WebView and plays a public YouTube video without audio"]
fn an_embedded_youtube_video_reaches_playing() -> Result<()> {
    crate::validate_ui_fixture_directory()?;
    if std::env::var_os("CAMPFIRE_YOUTUBE_QA_BYPASS").is_some() {
        let adapter = crate::networking::vpn_bypass::connected_test_adapter()?;
        crate::networking::vpn_bypass::configure(Some(&adapter));
    }
    let video = "M7lc1UVf-VE";
    ensure!(
        super::super::video_links::full_preview_available(video),
        "YouTube did not return the title, channel and cover"
    );
    let profile = crate::storage::DataPaths::initialize()?.root;
    let result = Arc::new(std::sync::Mutex::new(None));
    let report = result.clone();

    struct Fixture {
        profile: std::path::PathBuf,
        browser: Option<BrowserRuntime>,
        view: Option<PlayerView>,
        started: std::time::Instant,
        report: Arc<std::sync::Mutex<Option<Result<()>>>>,
    }

    impl eframe::App for Fixture {
        fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
            let context = interface.ctx();
            #[cfg(target_os = "linux")]
            pump();
            let bounds =
                egui::Rect::from_min_size(egui::pos2(12.0, 12.0), egui::vec2(520.0, 310.0));
            if self.view.is_none() {
                match start(
                    &mut self.browser,
                    &self.profile,
                    frame,
                    context,
                    bounds,
                    "M7lc1UVf-VE",
                ) {
                    Ok(view) => self.view = Some(view),
                    Err(error) => {
                        *self.report.lock().unwrap() = Some(Err(error));
                        context.send_viewport_cmd(egui::ViewportCommand::Close);
                        return;
                    }
                }
            }
            let view = self.view.as_ref().unwrap();
            let code = view.playback_status.load(Ordering::Relaxed);
            if code == u32::MAX - 1
                || view.failed()
                || self.started.elapsed() > Duration::from_secs(28)
            {
                *self.report.lock().unwrap() = Some(if code == u32::MAX - 1 {
                    Ok(())
                } else {
                    Err(anyhow::anyhow!(
                        "YouTube did not start playback, browser response {code}"
                    ))
                });
                self.view = None;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                context.request_repaint_after(Duration::from_millis(20));
            }
        }
    }

    eframe::run_native(
        "Campfire · YouTube QA",
        eframe::NativeOptions {
            persist_window: false,
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([580.0, 360.0])
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                #[cfg(windows)]
                use winit::platform::windows::EventLoopBuilderExtWindows;
                #[cfg(target_os = "linux")]
                use winit::platform::x11::EventLoopBuilderExtX11;
                builder.with_any_thread(true);
            })),
            ..Default::default()
        },
        Box::new(move |_| {
            Ok(Box::new(Fixture {
                profile,
                browser: None,
                view: None,
                started: std::time::Instant::now(),
                report,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    let outcome = result
        .lock()
        .unwrap()
        .take()
        .context("The player fixture did not complete")?;
    outcome?;
    println!("YouTube card returned title, channel and cover; native player reached PLAYING");
    Ok(())
}
