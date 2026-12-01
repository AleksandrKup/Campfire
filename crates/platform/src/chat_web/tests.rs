use super::*;
use anyhow::{Context, ensure};
use campfire_infrastructure::storage::{initialize_fixture, validate_ui_fixture_directory};
use std::{net::SocketAddrV4, time::Instant};
use tokio::net::TcpStream;

fn video() -> VideoId {
    WebLink::parse("https://youtu.be/M7lc1UVf-VE")
        .unwrap()
        .youtube_id()
        .unwrap()
}

#[test]
fn private_page_only_serves_the_selected_video() -> Result<()> {
    validate_ui_fixture_directory()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let (url, server) = serve_player(video(), Language::English).await?;
            let (address, route) = url
                .strip_prefix("http://")
                .unwrap()
                .split_once('/')
                .unwrap();
            let address: SocketAddrV4 = address.parse()?;
            assert!(address.ip().is_loopback());
            let get = |route: String| async move {
                let mut client = TcpStream::connect(address).await?;
                client
                    .write_all(
                        format!("GET /{route} HTTP/1.1\r\nHost: {address}\r\n\r\n").as_bytes(),
                    )
                    .await?;
                let mut response = String::new();
                client.read_to_string(&mut response).await?;
                Ok::<_, std::io::Error>(response)
            };
            let content = get(route.to_owned()).await?;
            assert!(content.starts_with("HTTP/1.1 200 OK"));
            assert!(content.contains("Referrer-Policy: strict-origin-when-cross-origin"));
            assert!(content.contains("https://www.youtube-nocookie.com/embed/M7lc1UVf-VE"));
            assert!(content.contains("<html lang=\"en\">"));
            assert!(get("other".into()).await?.starts_with("HTTP/1.1 404"));
            drop(Page {
                url,
                profile: PathBuf::new(),
                parent: OnceLock::new(),
                server,
            });
            tokio::task::yield_now().await;
            assert!(TcpStream::connect(address).await.is_err());
            Ok(())
        })
}

#[test]
#[ignore = "Opens a native WebView and plays a public YouTube video muted"]
fn embedded_video_reaches_playing() -> Result<()> {
    validate_ui_fixture_directory()?;
    let profile = initialize_fixture()?.root;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let id = video();
            let preview = campfire_infrastructure::youtube_preview::fetch(id)
                .await
                .ok()
                .context("Could not fetch the public video preview")?;
            ensure!(
                !preview.title.is_empty() && !preview.channel.is_empty() && preview.cover.is_some(),
                "Incomplete public video preview"
            );
            let (url, server) = serve_player(id, Language::Russian).await?;
            let (_owner, handle) = fixture_window()?;
            let page = Arc::new(Page {
                url,
                profile,
                server,
                parent: OnceLock::new(),
            });
            // _owner keeps the created window alive through the lifetime of the child WebView.
            let layout = page
                .bind(unsafe { raw_window_handle::WindowHandle::borrow_raw(handle) })
                .ok()
                .context("Could not bind the fixture window")?;
            ensure!(
                layout == PlayerLayout::Embedded,
                "Expected an embedded child window"
            );
            let bounds = PlayerBounds {
                x: 8,
                y: 40,
                width: 640,
                height: 360,
            };
            let mut player = page.create(bounds)?;
            player
                .place(PlayerBounds {
                    x: 12,
                    y: 44,
                    width: 620,
                    height: 350,
                })
                .ok()
                .context("Could not resize the native child")?;
            let start = Instant::now();
            loop {
                #[cfg(windows)]
                {
                    use ::windows::Win32::UI::WindowsAndMessaging::{
                        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
                    };
                    // The slot runs without Iced/Winit, so dispatch this fixture thread's own Win32 messages.
                    let mut message = MSG::default();
                    unsafe {
                        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
                ensure!(
                    player.poll().ok() == Some(true),
                    "The native player reported the video unavailable"
                );
                if player.playing.load(Ordering::Relaxed) {
                    return Ok(());
                }
                ensure!(
                    start.elapsed() < Duration::from_secs(30),
                    "No PLAYING event received from YouTube"
                );
                tokio::time::sleep(Duration::from_millis(16)).await;
            }
        })
}

#[cfg(target_os = "linux")]
fn fixture_window() -> Result<(
    x11rb::rust_connection::RustConnection,
    raw_window_handle::RawWindowHandle,
)> {
    use x11rb::{
        connection::Connection,
        protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass},
    };
    let (connection, screen) = x11rb::connect(None)?;
    let root = &connection.setup().roots[screen];
    let window = connection.generate_id()?;
    connection
        .create_window(
            root.root_depth,
            window,
            root.root,
            0,
            0,
            680,
            430,
            0,
            WindowClass::INPUT_OUTPUT,
            root.root_visual,
            &CreateWindowAux::new(),
        )?
        .check()?;
    connection.map_window(window)?.check()?;
    connection.flush()?;
    let raw = raw_window_handle::XlibWindowHandle::new(window.into());
    Ok((connection, raw_window_handle::RawWindowHandle::Xlib(raw)))
}

#[cfg(windows)]
fn fixture_window() -> Result<(impl Drop, raw_window_handle::RawWindowHandle)> {
    use ::windows::{
        Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, SW_SHOW, ShowWindow, WS_CLIPCHILDREN,
                WS_OVERLAPPEDWINDOW,
            },
        },
        core::w,
    };
    struct Owner(HWND);
    impl Drop for Owner {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    // This test creates and destroys its own parent on the test thread.
    let window = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("Campfire · YouTube QA"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            0,
            0,
            680,
            430,
            None,
            None,
            None,
            None,
        )?
    };
    let _ = unsafe { ShowWindow(window, SW_SHOW) };
    let hwnd = std::num::NonZeroIsize::new(window.0 as isize).context("Null window")?;
    let raw = raw_window_handle::Win32WindowHandle::new(hwnd);
    Ok((
        Owner(window),
        raw_window_handle::RawWindowHandle::Win32(raw),
    ))
}
