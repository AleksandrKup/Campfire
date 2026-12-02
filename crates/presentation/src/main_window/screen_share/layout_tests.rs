use super::*;
use crate::live_video::{LiveVideo, OverlayPlacement};
use campfire_application::{live_video::VideoSource, profile::Language};
use iced::{
    Element, Length, Point, Rectangle, Size,
    advanced::{Layout, layout, widget::Tree},
    widget::row,
};
use std::{sync::Arc, time::Instant};

fn panel(selected: bool) -> Panel {
    let copy = crate::localization::main_window_copy(Language::English).screen_share;
    let mut panel = Panel::new(
        copy,
        Preferences {
            quality: ShareQuality {
                encoder: EncoderMode::default(),
                resolution: ShareResolution::Original,
                frames_per_second: 60,
                minimum_bitrate_mbps: 0,
                bitrate_limit_mbps: None,
            },
            audio_enabled: true,
            audio_source: ScreenAudioSelection::FollowVideo,
        },
    );
    panel.dialog = true;
    if selected {
        let source = Choice {
            name: SourceLabel::SystemPicker,
            value: ScreenSource::Display(None),
        };
        panel.sources.push(source.clone());
        panel.selected = Some(source);
    }
    panel
}

fn renderer() -> iced::Renderer {
    iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(
        iced::Font::DEFAULT,
        16.into(),
    ))
}

#[derive(Default)]
struct Video {
    #[cfg(windows)]
    paints: std::sync::Mutex<Vec<(String, Vec<campfire_application::live_video::TileOcclusion>)>>,
}

impl VideoSource for Video {
    fn prepare(&self, _: &str, _: Instant) -> Option<std::time::Duration> {
        None
    }

    fn record_draw(&self, _: &str, _: u64) {}

    fn raster(&self, _: &str) -> Option<campfire_application::live_video::RasterFrame> {
        None
    }

    #[cfg(windows)]
    fn open_scene(
        &self,
        _: isize,
    ) -> Option<std::rc::Rc<dyn campfire_application::live_video::NativeScene>> {
        None
    }

    #[cfg(windows)]
    fn use_raster(&self, _: &str) {}
}

fn modal<'a>(video: &'a LiveVideo, panel: &'a Panel) -> Element<'a, Message> {
    video.overlay(
        row![
            video.tile("first"),
            video.tile("second"),
            video.tile("third"),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into(),
        panel.dialog(&[]),
        OverlayPlacement::CenterModal,
    )
}

fn layout_modal(element: &mut Element<'_, Message>, tree: &mut Tree, size: Size) -> layout::Node {
    element
        .as_widget_mut()
        .layout(tree, &renderer(), &layout::Limits::new(Size::ZERO, size))
}

fn modal_bounds(node: &layout::Node) -> Rectangle {
    Layout::new(node)
        .children()
        .nth(1)
        .expect("open modal is the second stack layer")
        .children()
        .next()
        .expect("the modal positioner contains the responsive card")
        .bounds()
}

#[test]
fn actual_share_dialog_uses_card_bounds_after_window_and_interface_scale_changes() {
    let video = LiveVideo::new(Arc::new(Video::default()));
    for selected in [false, true] {
        let panel = panel(selected);
        let mut element = modal(&video, &panel);
        let mut tree = Tree::new(element.as_widget());
        // The layout receives logical dimensions after system DPI and the
        // selected interface scale. Reuse the widget tree while resizing.
        for size in [
            Size::new(1600.0, 900.0),
            Size::new(800.0, 600.0),
            Size::new(640.0, 480.0),
            Size::new(960.0, 540.0),
            Size::new(1600.0, 900.0),
        ] {
            let node = layout_modal(&mut element, &mut tree, size);
            let bounds = modal_bounds(&node);
            assert!(bounds.width <= 620.0, "{size:?}: {bounds:?}");
            assert!(bounds.height <= size.height - 32.0, "{size:?}: {bounds:?}");
            assert_eq!(
                bounds.center(),
                Point::new(size.width / 2.0, size.height / 2.0)
            );

            let responsive = Layout::new(&node)
                .children()
                .nth(1)
                .unwrap()
                .children()
                .next()
                .unwrap();
            let painted_card = responsive.children().next().unwrap().bounds();
            assert_eq!(
                bounds, painted_card,
                "only the painted card may cover video"
            );
            assert!(!bounds.contains(Point::new(20.0, size.height / 2.0)));
            assert!(!bounds.contains(Point::new(size.width - 20.0, size.height / 2.0)));
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use campfire_application::live_video::{NativeLayer, NativeScene, TileBounds, TileOcclusion};
    use iced::{Theme, advanced::renderer::Style, mouse};
    use std::rc::Rc;

    struct RecordingSource(Arc<Video>);

    impl VideoSource for RecordingSource {
        fn prepare(&self, _: &str, _: Instant) -> Option<std::time::Duration> {
            None
        }

        fn record_draw(&self, _: &str, _: u64) {}

        fn raster(&self, _: &str) -> Option<campfire_application::live_video::RasterFrame> {
            None
        }

        fn open_scene(&self, _: isize) -> Option<Rc<dyn NativeScene>> {
            Some(Rc::new(RecordingScene(self.0.clone())))
        }

        fn use_raster(&self, _: &str) {}
    }

    struct RecordingScene(Arc<Video>);

    impl NativeScene for RecordingScene {
        fn layer(&self) -> Box<dyn NativeLayer> {
            Box::new(RecordingLayer(self.0.clone()))
        }

        fn set_visible(&self, _: bool) {}
    }

    struct RecordingLayer(Arc<Video>);

    impl NativeLayer for RecordingLayer {
        fn paint(&mut self, peer: &str, _: TileBounds, masks: &[TileOcclusion], _: f32) {
            self.0
                .paints
                .lock()
                .unwrap()
                .push((peer.to_owned(), masks.to_vec()));
        }
    }

    #[test]
    fn opening_and_closing_real_share_dialog_keeps_three_native_streams_and_masks_only_the_card() {
        let source = Arc::new(Video::default());
        let mut video = LiveVideo::new(Arc::new(RecordingSource(source.clone())));
        video.attach(Some(1));
        let mut panel = panel(true);
        panel.dialog = false;
        let initial = modal(&video, &panel);
        let mut tree = Tree::new(initial.as_widget());
        drop(initial);
        let size = Size::new(1600.0, 900.0);
        for open in [true, false, true, false] {
            panel.dialog = open;
            let mut element = modal(&video, &panel);
            tree.diff(element.as_widget());
            let node = layout_modal(&mut element, &mut tree, size);
            let bounds = open.then(|| modal_bounds(&node));
            let mut renderer = renderer();
            element.as_widget().draw(
                &tree,
                &mut renderer,
                &Theme::Dark,
                &Style::default(),
                Layout::new(&node),
                mouse::Cursor::Unavailable,
                &Rectangle::with_size(size),
            );
            let paints = std::mem::take(&mut *source.paints.lock().unwrap());
            assert_eq!(paints.len(), 3, "all three streams must keep painting");
            for ((peer, masks), expected_peer) in paints.iter().zip(["first", "second", "third"]) {
                assert_eq!(peer, expected_peer);
                if let Some(bounds) = bounds {
                    assert_eq!(masks.len(), 1);
                    assert_eq!(
                        masks[0].bounds,
                        TileBounds {
                            x: bounds.x,
                            y: bounds.y,
                            width: bounds.width,
                            height: bounds.height,
                        }
                    );
                    assert!(masks[0].bounds.width <= 620.0);
                    assert_eq!(
                        masks[0].corner_radius,
                        crate::main_window::appearance::DIALOG_RADIUS
                    );
                } else {
                    assert!(
                        masks.is_empty(),
                        "closed dialog must leave no stale clipping"
                    );
                }
            }
        }
    }
}
