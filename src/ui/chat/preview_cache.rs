use eframe::egui;
use std::{collections::VecDeque, sync::mpsc};

const CACHE_SIZE: usize = 24;
const MAX_WORKERS: usize = 2;

struct Pending<Key, Metadata> {
    key: Key,
    result: mpsc::Receiver<Option<(Metadata, Option<image::RgbaImage>)>>,
    discard: bool,
}

pub(super) struct CachedPreview<Metadata> {
    pub(super) metadata: Metadata,
    pub(super) texture: Option<egui::TextureHandle>,
}

pub(super) struct TextureCache<Key, const CAPACITY: usize = CACHE_SIZE, Metadata = ()> {
    ready: VecDeque<(Key, Option<CachedPreview<Metadata>>)>,
    pending: Vec<Pending<Key, Metadata>>,
}

impl<Key, const CAPACITY: usize, Metadata> Default for TextureCache<Key, CAPACITY, Metadata> {
    fn default() -> Self {
        Self {
            ready: VecDeque::new(),
            pending: Vec::new(),
        }
    }
}

impl<Key: Eq, const CAPACITY: usize> TextureCache<Key, CAPACITY> {
    pub(super) fn request(
        &mut self,
        context: &egui::Context,
        key: Key,
        load: impl FnOnce() -> Option<image::RgbaImage> + Send + 'static,
    ) -> bool {
        self.request_preview(context, key, || load().map(|image| ((), Some(image))))
    }

    pub(super) fn get(&mut self, key: &Key) -> Option<Option<&egui::TextureHandle>> {
        self.get_preview_matching(|cached| cached == key)
            .map(|result| result.and_then(|preview| preview.texture.as_ref()))
    }
}

impl<Key: Eq, const CAPACITY: usize, Metadata: Send + 'static>
    TextureCache<Key, CAPACITY, Metadata>
{
    pub(super) fn invalidate(&mut self, remove: impl Fn(&Key) -> bool) {
        self.ready.retain(|(key, _)| !remove(key));
        for job in &mut self.pending {
            job.discard |= remove(&job.key);
        }
    }

    pub(super) fn poll(&mut self, context: &egui::Context) {
        let mut index = 0;
        while index < self.pending.len() {
            let result = match self.pending[index].result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            let job = self.pending.swap_remove(index);
            if job.discard {
                continue;
            }
            let preview = result.map(|(metadata, image)| {
                let texture = image.map(|image| {
                    let pixels = egui::ColorImage::from_rgba_unmultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    );
                    context.load_texture("chat-preview", pixels, egui::TextureOptions::LINEAR)
                });
                CachedPreview { metadata, texture }
            });
            self.ready.push_back((job.key, preview));
            if self.ready.len() > CAPACITY {
                self.ready.pop_front();
            }
        }
    }

    pub(super) fn get_preview_matching(
        &mut self,
        matches: impl Fn(&Key) -> bool,
    ) -> Option<Option<&CachedPreview<Metadata>>> {
        let index = self.ready.iter().position(|(cached, _)| matches(cached))?;
        let entry = self.ready.remove(index)?;
        self.ready.push_back(entry);
        self.ready.back().map(|(_, preview)| preview.as_ref())
    }

    pub(super) fn is_pending(&self, key: &Key) -> bool {
        self.pending.iter().any(|job| &job.key == key)
    }

    pub(super) fn request_preview(
        &mut self,
        context: &egui::Context,
        key: Key,
        load: impl FnOnce() -> Option<(Metadata, Option<image::RgbaImage>)> + Send + 'static,
    ) -> bool {
        if self.pending.len() >= MAX_WORKERS || self.is_pending(&key) {
            return false;
        }
        let (sender, receiver) = mpsc::channel();
        let repaint = context.clone();
        let spawned = std::thread::Builder::new()
            .name("campfire-chat-preview".into())
            .spawn(move || {
                let _ = sender.send(load());
                repaint.request_repaint();
            });
        self.pending.push(Pending {
            key,
            result: receiver,
            discard: false,
        });
        if spawned.is_err() {
            context.request_repaint();
        }
        true
    }
}

pub(super) fn show_image(
    interface: &mut egui::Ui,
    texture: &egui::TextureHandle,
) -> egui::Response {
    let width = interface.available_width().clamp(1.0, 380.0);
    interface.add(
        egui::Image::new(texture)
            .fit_to_original_size(1.5)
            .max_size(egui::vec2(width, 214.0))
            .sense(egui::Sense::click())
            .maintain_aspect_ratio(true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_preview_fits_a_narrow_chat_column() {
        let context = egui::Context::default();
        let texture = context.load_texture(
            "preview-width-test",
            egui::ColorImage::filled([256, 128], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            interface.set_max_width(115.0);
            let available = interface.available_width();
            let size = show_image(interface, &texture).rect.size();
            assert!(size.x > 0.0 && size.x <= available);
            assert!((size.x / size.y - 2.0).abs() < 0.01);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn invalidating_a_pending_preview_prevents_replacing_new_data_with_its_result() {
        let context = egui::Context::default();
        let (stale_sender, stale_receiver) = mpsc::channel();
        let mut cache = TextureCache::<u8>::default();
        cache.pending.push(Pending {
            key: 1,
            result: stale_receiver,
            discard: false,
        });
        cache.invalidate(|key| *key == 1);
        stale_sender.send(None).unwrap();
        cache.poll(&context);
        assert!(cache.get(&1).is_none());
        let (fresh_sender, fresh_receiver) = mpsc::channel();
        cache.pending.push(Pending {
            key: 1,
            result: fresh_receiver,
            discard: false,
        });
        fresh_sender
            .send(Some(((), Some(image::RgbaImage::new(2, 1)))))
            .unwrap();
        cache.poll(&context);
        assert_eq!(cache.get(&1).flatten().unwrap().size(), [2, 1]);
    }
}
