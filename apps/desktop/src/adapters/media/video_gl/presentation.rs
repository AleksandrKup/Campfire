use super::{DecodedVideoFrame, Renderer};
use crate::media::video::Player;
use campfire_application::playback::{FramePresentation, Playback};
use eframe::{egui, glow};
use std::{collections::HashMap, sync::Arc};

pub(crate) struct VideoPresentation {
    renderers: HashMap<String, Renderer>,
    graphics_context: Option<Arc<glow::Context>>,
}

impl VideoPresentation {
    pub(crate) fn new(context: &eframe::CreationContext<'_>) -> Self {
        Self {
            renderers: HashMap::new(),
            graphics_context: context.gl.clone(),
        }
    }

    pub(crate) fn watch(&mut self, peer: String, player: &Player) {
        self.renderers
            .entry(peer)
            .or_insert_with(|| Renderer::with_statistics(player.stats.clone()));
    }

    pub(crate) fn unwatch(&mut self, peer: &str) {
        if let Some(mut renderer) = self.renderers.remove(peer)
            && let Some(graphics_context) = &self.graphics_context
        {
            renderer.destroy(graphics_context);
        }
    }

    pub(crate) fn draw_tile(
        &self,
        playback: &Playback<Player>,
        peer: &str,
        interface: &mut egui::Ui,
        bounds: egui::Rect,
    ) -> bool {
        let Some((frame, renderer)) = self.picture(playback, peer) else {
            return false;
        };
        renderer.show_fitted(interface, frame.clone(), bounds);
        true
    }

    pub(crate) fn detached_frame(
        &self,
        playback: &Playback<Player>,
        peer: &str,
    ) -> Option<DetachedFrame> {
        let (frame, renderer) = self.picture(playback, peer)?;
        Some(DetachedFrame {
            frame: frame.clone(),
            renderer: renderer.clone(),
        })
    }

    fn picture<'frame, 'renderer>(
        &'renderer self,
        playback: &'frame Playback<Player>,
        peer: &str,
    ) -> Option<(&'frame Arc<DecodedVideoFrame>, &'renderer Renderer)> {
        Some((playback.frame(peer)?, self.renderers.get(peer)?))
    }

    pub(crate) fn shutdown(&mut self, graphics_context: Option<&glow::Context>) {
        if let Some(graphics_context) = graphics_context {
            for (_, mut renderer) in self.renderers.drain() {
                renderer.destroy(graphics_context);
            }
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn presented_on_gpu(&self, peer: &str, frame_id: u64) -> bool {
        self.renderers
            .get(peer)
            .is_some_and(|renderer| renderer.presented_on_gpu(frame_id))
    }
}

pub(crate) struct DetachedFrame {
    frame: Arc<DecodedVideoFrame>,
    renderer: Renderer,
}

impl FramePresentation for DetachedFrame {
    type Target<'surface> = (&'surface mut egui::Ui, egui::Rect);

    fn frame_id(&self) -> u64 {
        self.frame.frame_id()
    }

    fn present(&self, (interface, bounds): Self::Target<'_>) {
        self.renderer
            .show_fitted(interface, self.frame.clone(), bounds);
    }
}
