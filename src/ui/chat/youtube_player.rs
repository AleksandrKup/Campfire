use super::video_links::open_browser;
use crate::localization::tr;
use eframe::egui;
use std::path::Path;

#[cfg(any(windows, target_os = "linux"))]
mod native;

#[derive(Default)]
pub(super) struct YoutubePlayer {
    active: Option<Playback>,
    #[cfg(any(windows, target_os = "linux"))]
    browser: Option<native::BrowserRuntime>,
}

struct Playback {
    id: String,
    url: String,
    unavailable: bool,
    #[cfg(any(windows, target_os = "linux"))]
    view: Option<native::PlayerView>,
}

impl YoutubePlayer {
    pub(super) fn open(&mut self, id: &str, url: &str) {
        self.active = Some(Playback {
            id: id.into(),
            url: url.into(),
            unavailable: false,
            #[cfg(any(windows, target_os = "linux"))]
            view: None,
        });
    }

    pub(super) fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn close(&mut self) {
        self.active = None;
    }

    pub(super) fn draw(&mut self, context: &egui::Context, frame: &eframe::Frame, profile: &Path) {
        let Some(playback) = &mut self.active else {
            return;
        };
        #[cfg(target_os = "linux")]
        native::pump();
        #[cfg(target_os = "linux")]
        if playback
            .view
            .as_ref()
            .is_some_and(native::PlayerView::closed)
        {
            self.close();
            return;
        }
        #[cfg(any(windows, target_os = "linux"))]
        if playback
            .view
            .as_ref()
            .is_some_and(native::PlayerView::failed)
        {
            playback.view = None;
            playback.unavailable = true;
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (&playback.id, frame, profile);
            playback.unavailable = true;
        }
        let screen = context.content_rect();
        let width = (screen.width() - 40.0).clamp(1.0, 780.0);
        let height = (width * 9.0 / 16.0).min(screen.height() - 110.0);
        let modal =
            egui::Modal::new(egui::Id::new("campfire-youtube-player")).show(context, |interface| {
                interface.set_max_width(width);
                let close = interface
                    .horizontal_wrapped(|interface| {
                        interface.strong("YouTube");
                        if interface.button(tr!(open_video_in_browser)).clicked() {
                            open_browser(context, &playback.url);
                            return true;
                        }
                        interface.button(tr!(close)).clicked()
                    })
                    .inner;
                let bounds = if playback.unavailable || width < 200.0 || height < 200.0 {
                    interface.label(tr!(youtube_player_unavailable));
                    None
                } else {
                    let (rect, _) = interface
                        .allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
                    let rect = rect.intersect(interface.clip_rect()).intersect(screen);
                    (rect.width() >= 200.0 && rect.height() >= 200.0).then_some(rect)
                };
                (close, bounds)
            });
        let (close, bounds) = modal.inner;
        if close || modal.should_close() {
            self.close();
            return;
        }
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(bounds) = bounds {
            let result = if let Some(view) = &mut playback.view {
                view.place(context, bounds)
            } else {
                native::start(
                    &mut self.browser,
                    profile,
                    frame,
                    context,
                    bounds,
                    &playback.id,
                )
                .map(|view| playback.view = Some(view))
            };
            if result.is_err() {
                playback.view = None;
                playback.unavailable = true;
                context.request_repaint();
            }
        } else {
            playback.view = None;
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = bounds;
    }
}
