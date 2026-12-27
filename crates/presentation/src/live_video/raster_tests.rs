use super::*;
use campfire_application::live_video::RasterFrame;
use iced::{Color, Font, advanced::renderer::Headless};
use std::{sync::Mutex, time::Instant};

#[derive(Default)]
struct Source {
    frame: Mutex<Option<RasterFrame>>,
    drawn: Mutex<Vec<u64>>,
    delay: Option<Duration>,
}

impl VideoSource for Source {
    fn prepare(&self, _: &str, _: Instant) -> Option<Duration> {
        self.delay
    }
    fn record_draw(&self, _: &str, frame: u64) {
        self.drawn.lock().unwrap().push(frame);
    }
    fn raster(&self, _: &str) -> Option<RasterFrame> {
        self.frame.lock().unwrap().clone()
    }
    #[cfg(windows)]
    fn open_scene(&self, _: isize) -> Option<std::rc::Rc<dyn NativeScene>> {
        None
    }
    #[cfg(windows)]
    fn use_raster(&self, _: &str) {}
}

fn exercise_renderer(mut renderer: Renderer, width: u32, height: u32, frames: u64) {
    exercise_renderer_with_paint_hook(&mut renderer, width, height, frames, |_, _| {});
}

fn exercise_renderer_with_paint_hook(
    renderer: &mut Renderer,
    width: u32,
    height: u32,
    frames: u64,
    mut after_paint: impl FnMut(u64, bool),
) {
    let source = Arc::new(Source::default());
    let video = LiveVideo::new(source.clone());
    let mut tile: Element<'_, ()> = video.tile("peer");
    let mut tree = Tree::new(tile.as_widget());
    let size = Size::new(64.0, 36.0);
    let viewport = Rectangle::with_size(size);
    let node =
        tile.as_widget_mut()
            .layout(&mut tree, renderer, &layout::Limits::new(Size::ZERO, size));
    let theme = Theme::Dark;
    let draw = |renderer: &mut Renderer| {
        iced::advanced::Renderer::reset(renderer, viewport);
        tile.as_widget().draw(
            &tree,
            renderer,
            &theme,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &viewport,
        );
        renderer.screenshot(Size::new(64, 36), 1.0, Color::BLACK)
    };
    for frame in 1..=frames {
        let color = if frame % 2 == 0 {
            [225, 15, 20, 255]
        } else {
            [20, 225, 15, 255]
        };
        *source.frame.lock().unwrap() = Some(RasterFrame {
            id: frame,
            width,
            height,
            pixels: color.repeat(width as usize * height as usize).into(),
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let pixels = draw(renderer);
            let drawn = source.drawn.lock().unwrap().last().copied();
            after_paint(frame, drawn == Some(frame));
            if frame > 1 && drawn != Some(frame) {
                let center = (18 * 64 + 32) * 4;
                let expected = if frame % 2 == 0 {
                    [20, 225, 15, 255]
                } else {
                    [225, 15, 20, 255]
                };
                assert!(
                    pixels[center..center + 4]
                        .iter()
                        .zip(expected)
                        .all(|(actual, previous)| (*actual as i16 - previous as i16).abs() <= 3),
                    "The last ready image changed while frame {frame} was uploading"
                );
            }
            if drawn == Some(frame) {
                let center = (18 * 64 + 32) * 4;
                let actual = &pixels[center..center + 4];
                for (actual, expected) in actual.iter().zip(color) {
                    assert!(
                        (*actual as i16 - expected as i16).abs() <= 3,
                        "frame {frame}: got {actual}, expected {expected}"
                    );
                }
                break;
            }
            assert!(
                Instant::now() < deadline,
                "frame {frame} did not finish its GPU upload"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        if frame % 50 == 0 {
            eprintln!(
                "raster soak: pid={}, completed {frame}/{frames}",
                std::process::id()
            );
        }
    }
    *source.frame.lock().unwrap() = None;
    let pixels = draw(renderer);
    assert!(
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| *pixel == [0, 0, 0, 255])
    );
    let state = tree.state.downcast_ref::<TileState>();
    assert!(state.raster.borrow().current().is_none());
}

#[path = "raster_multiwindow_tests.rs"]
mod multiwindow;

fn stage_upload(state: &TileState) {
    state.raster.borrow_mut().select(Some("peer"));
    *state.staged_upload.borrow_mut() = Some(StagedUpload {
        handle: image::Handle::from_rgba(1, 1, vec![1, 2, 3, 255]),
        completion: state.raster.borrow_mut().begin(1).unwrap(),
    });
}

#[test]
fn hiding_a_window_discards_nested_staged_uploads_without_a_redraw() {
    let video = LiveVideo::new(Arc::new(Source::default()));
    let root: Element<'_, ()> = iced::widget::column![video.tile("peer")].into();
    let tree = Tree::new(root.as_widget());
    let state = tree.children[0].state.downcast_ref::<TileState>();
    stage_upload(state);
    release_window_tiles(&tree);
    assert!(state.staged_upload.borrow().is_none());
    assert!(!state.raster.borrow().is_pending());
}

#[test]
fn redraws_follow_the_visible_video_owner_and_stop_for_a_clipped_tile() {
    let video = LiveVideo::new(Arc::new(Source {
        delay: Some(Duration::from_micros(16_667)),
        ..Source::default()
    }));
    let mut tile: Element<'_, ()> = video.tile("peer");
    let mut tree = Tree::new(tile.as_widget());
    let size = Size::new(640., 360.);
    let renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
    let node =
        tile.as_widget_mut()
            .layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
    let now = Instant::now();
    let visible = Rectangle::with_size(size);
    let mut redraw = |tree: &mut Tree, viewport| {
        let mut messages = Vec::new();
        let mut shell = Shell::new(&mut messages);
        tile.as_widget_mut().update(
            tree,
            &Event::Window(window::Event::RedrawRequested(now)),
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &renderer,
            &mut iced::advanced::clipboard::Null,
            &mut shell,
            &viewport,
        );
        shell.redraw_request()
    };
    let due = window::RedrawRequest::At(now + Duration::from_micros(16_667));
    assert_eq!(redraw(&mut tree, visible), due);
    // A scrollable can update a clipped child without ever drawing it again.
    stage_upload(tree.state.downcast_ref::<TileState>());
    assert_eq!(
        redraw(&mut tree, Rectangle { x: 640., ..visible }),
        window::RedrawRequest::Wait
    );
    let state = tree.state.downcast_ref::<TileState>();
    assert!(state.staged_upload.borrow().is_none());
    assert!(!state.raster.borrow().is_pending());
    #[cfg(windows)]
    {
        struct Playing(&'static str);
        impl NativeLayer for Playing {
            fn paint(
                &mut self,
                _: &str,
                _: TileBounds,
                _: &[campfire_application::live_video::TileOcclusion],
                _: f32,
            ) {
            }
            fn drives_playback(&self, peer: &str) -> bool {
                self.0 == peer
            }
        }
        for (peer, expected) in [("peer", window::RedrawRequest::Wait), ("replaced", due)] {
            tree.state
                .downcast_ref::<TileState>()
                .layer
                .replace(Some(Box::new(Playing(peer))));
            assert_eq!(redraw(&mut tree, visible), expected);
        }
    }
}

#[cfg(windows)]
#[test]
fn fully_clipped_tile_releases_its_native_visual() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Layer(Arc<AtomicUsize>);
    impl NativeLayer for Layer {
        fn paint(
            &mut self,
            _: &str,
            _: TileBounds,
            _: &[campfire_application::live_video::TileOcclusion],
            _: f32,
        ) {
        }
    }
    impl Drop for Layer {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    let video = LiveVideo::new(Arc::new(Source::default()));
    let mut tile: Element<'_, ()> = video.tile("peer");
    let mut tree = Tree::new(tile.as_widget());
    let dropped = Arc::new(AtomicUsize::new(0));
    *tree.state.downcast_ref::<TileState>().layer.borrow_mut() =
        Some(Box::new(Layer(dropped.clone())));
    let mut renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
    let node = tile.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &layout::Limits::new(Size::ZERO, Size::new(64.0, 36.0)),
    );
    tile.as_widget().draw(
        &tree,
        &mut renderer,
        &Theme::Dark,
        &renderer::Style {
            text_color: Color::WHITE,
        },
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &Rectangle {
            x: 100.0,
            y: 100.0,
            width: 100.0,
            height: 100.0,
        },
    );
    assert_eq!(dropped.load(Ordering::Relaxed), 1);
    assert!(
        tree.state
            .downcast_ref::<TileState>()
            .layer
            .borrow()
            .is_none()
    );
}

#[test]
fn hover_shows_only_the_current_streams_controls_and_keeps_drawing_video() {
    use iced::{
        Point,
        widget::{container, space, stack},
    };
    let mut renderer = Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into()));
    let source = Arc::new(Source::default());
    let video = LiveVideo::new(source.clone());
    let controls: Element<'_, ()> = container(space().width(16).height(12))
        .style(|_| container::Style::default().background(Color::WHITE))
        .into();
    #[cfg(windows)]
    let chrome = Chrome::default();
    #[cfg(windows)]
    let controls = chrome.cover(controls);
    let mut tile: Element<'_, ()> = stack![video.tile("peer"), controls_on_hover(controls)].into();
    let mut tree = Tree::new(tile.as_widget());
    let size = Size::new(64., 36.);
    let viewport = Rectangle::with_size(size);
    let node =
        tile.as_widget_mut()
            .layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
    for (frame, cursor, visible) in [
        (1, mouse::Cursor::Unavailable, false),
        (2, mouse::Cursor::Available(Point::new(62., 32.)), true),
        (3, mouse::Cursor::Available(Point::new(65., 12.)), false),
        (4, mouse::Cursor::Available(Point::new(4., 4.)), true),
        (5, mouse::Cursor::Unavailable, false),
    ] {
        let color = [20 * frame as u8, 80, 135, 255];
        *source.frame.lock().unwrap() = Some(RasterFrame {
            id: frame,
            width: 64,
            height: 36,
            pixels: color.repeat(64 * 36).into(),
        });
        iced::advanced::Renderer::reset(&mut renderer, viewport);
        tile.as_widget().draw(
            &tree,
            &mut renderer,
            &Theme::Dark,
            &renderer::Style {
                text_color: Color::WHITE,
            },
            Layout::new(&node),
            cursor,
            &viewport,
        );
        let screenshot = renderer.screenshot(Size::new(64, 36), 1.0, Color::BLACK);
        let pixels = screenshot.as_chunks::<4>().0;
        assert_eq!(pixels[4 * 64 + 4], if visible { [255; 4] } else { color });
        assert_eq!(pixels[18 * 64 + 32], color);
        #[cfg(windows)]
        chrome.with_bounds(|bounds| assert_eq!(bounds.len(), usize::from(visible)));
    }
    assert_eq!(*source.drawn.lock().unwrap(), [1, 2, 3, 4, 5]);
}

#[test]
fn software_tile_draws_ready_pixels_and_releases_a_stopped_stream() {
    exercise_renderer(
        Renderer::Secondary(iced_tiny_skia::Renderer::new(Font::DEFAULT, 16.into())),
        640,
        360,
        12,
    );
}

#[test]
#[ignore = "Explicit headless GPU test with a single paused RGBA frame"]
fn gpu_still_frame_finishes_without_external_events_and_sleeps_after_restore() {
    let mut renderer = pollster::block_on(<Renderer as Headless>::new(
        Font::DEFAULT,
        16.into(),
        Some("wgpu"),
    ))
    .expect("A GPU renderer is required for this opt-in test");
    assert!(matches!(renderer, Renderer::Primary(_)));
    let source = Arc::new(Source::default());
    *source.frame.lock().unwrap() = Some(RasterFrame {
        id: 1,
        width: 640,
        height: 360,
        pixels: [225, 15, 20, 255].repeat(640 * 360).into(),
    });
    let video = LiveVideo::new(source);
    let mut tile: Element<'_, ()> = video.tile("peer");
    let mut tree = Tree::new(tile.as_widget());
    let size = Size::new(64., 36.);
    let viewport = Rectangle::with_size(size);
    let node =
        tile.as_widget_mut()
            .layout(&mut tree, &renderer, &layout::Limits::new(Size::ZERO, size));
    for _ in 0..2 {
        let mut now = Instant::now();
        for pass in 0..4 {
            let mut messages = vec![];
            let mut shell = Shell::new(&mut messages);
            tile.as_widget_mut().update(
                &mut tree,
                &Event::Window(window::Event::RedrawRequested(now)),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &renderer,
                &mut iced::advanced::clipboard::Null,
                &mut shell,
                &viewport,
            );
            iced::advanced::Renderer::reset(&mut renderer, viewport);
            tile.as_widget().draw(
                &tree,
                &mut renderer,
                &Theme::Dark,
                &renderer::Style {
                    text_color: Color::WHITE,
                },
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &viewport,
            );
            let pixels = renderer.screenshot(Size::new(64, 36), 1.0, Color::BLACK);
            match shell.redraw_request() {
                window::RedrawRequest::At(next) if pass < 3 => now = next,
                window::RedrawRequest::Wait => {
                    assert!(
                        pixels[(18 * 64 + 32) * 4] > 200,
                        "still frame was not painted"
                    );
                    break;
                }
                other => panic!("idle tile kept requesting redraws: {other:?}"),
            }
        }
        let state = tree.state.downcast_ref::<TileState>();
        assert!(state.raster.borrow().current().is_some());
        release_window_tiles(&tree);
        assert!(state.raster.borrow().current().is_none());
    }
}

#[test]
#[ignore = "Explicit synthetic 4K GPU upload soak; no screen capture or network"]
fn gpu_raster_tile_replaces_300_4k_frames_without_blank_uploads() {
    let renderer = pollster::block_on(<Renderer as Headless>::new(
        Font::DEFAULT,
        16.into(),
        Some("wgpu"),
    ))
    .expect("A GPU renderer is required for this opt-in test");
    assert!(
        matches!(renderer, Renderer::Primary(_)),
        "GPU test must not use tiny-skia"
    );
    exercise_renderer(renderer, 3840, 2160, 300);
}
