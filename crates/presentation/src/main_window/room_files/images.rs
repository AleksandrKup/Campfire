//! Keep the measured inline size when a clipped image releases its GPU texture.
use super::{FileInfo, Message, RoomFilesCopy, SessionId, Surface, appearance};
use campfire_application::chat::room_files::{AttachmentImages, FileTarget, ImageSize};
use iced::{
    ContentFit, Element, Length, Task,
    widget::{button, column, container, image, row, sensor, space, text},
};
use std::collections::{HashMap, VecDeque};

// A small panorama or icon need not occupy the cache slot of a 480×480 picture.
// Keep the original worst-case RGBA pixel budget as well as an entry limit.
const INLINE_PIXELS: u64 = 12 * 480 * 480;
const MAX_INLINE_IMAGES: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::main_window) struct Source {
    pub(super) target: FileTarget,
    pub(super) file: FileInfo,
    pub(super) own: bool,
}
#[derive(Clone, Debug)]
pub(in crate::main_window) enum Action {
    Visible(SessionId, Surface, Source),
    Expand(SessionId, Source),
    Loaded(SessionId, Option<Picture>),
    Hidden(SessionId, Surface, FileTarget),
}
#[derive(Debug, Clone)]
pub(in crate::main_window) struct Picture {
    width: u32,
    height: u32,
    handle: image::Handle,
}
#[derive(Default)]
pub(super) struct Images {
    textures: VecDeque<(Source, Picture)>,
    sizes: HashMap<String, (Source, Option<(u32, u32)>)>,
    size_order: VecDeque<String>,
    queue: VecDeque<PendingInline>,
    active: Option<Decode>,
    viewer: Option<(Source, Viewer)>,
    expand: bool,
}
enum Viewer {
    Loading,
    Ready(Picture),
    Failed,
}

// The same file can be on screen in the chat and in the attachment list.
// A single decode serves both. Only cancel a pending decode when both leave.
struct PendingInline {
    source: Source,
    visible: [bool; 2],
}

struct Decode {
    ticket: SessionId,
    source: Source,
    size: ImageSize,
    stale: bool,
}
impl Images {
    pub(super) fn is_open(&self) -> bool {
        self.viewer.is_some()
    }
    pub(super) fn close(&mut self) {
        self.viewer = None;
        self.expand = false;
    }
    pub(super) fn hide(&mut self, surface: Surface, hidden: impl Fn(&FileTarget) -> bool) {
        self.queue.retain_mut(|request| {
            if hidden(&request.source.target) {
                request.visible[surface as usize] = false;
            }
            request.visible.contains(&true)
        });
    }

    pub(super) fn invalidate(&mut self, predicate: impl Fn(&FileTarget) -> bool) {
        self.textures
            .retain(|(source, _)| !predicate(&source.target));
        self.sizes
            .retain(|_, (source, _)| !predicate(&source.target));
        self.size_order.retain(|id| self.sizes.contains_key(id));
        self.queue
            .retain(|request| !predicate(&request.source.target));
        if let Some(active) = &mut self.active
            && predicate(&active.source.target)
        {
            active.stale = true;
        }
        if self
            .viewer
            .as_ref()
            .is_some_and(|(source, _)| predicate(&source.target))
        {
            self.close();
        }
    }

    pub(super) fn has_local(&self, target: &FileTarget, file: &FileInfo) -> bool {
        self.sizes.get(&file.id).is_some_and(|(source, size)| {
            size.is_some() && source.target == *target && source.file == *file
        })
    }
    pub(super) fn inline<'a>(
        &'a self,
        row: Element<'a, Message>,
        session: SessionId,
        surface: Surface,
        source: Source,
        completed: Option<SessionId>,
    ) -> Element<'a, Message> {
        let picture = self
            .textures
            .iter()
            .find(|(other, _)| *other == source)
            .map(|(_, picture)| picture);
        let size = self
            .sizes
            .get(&source.file.id)
            .filter(|(other, _)| other == &source)
            .and_then(|(_, size)| *size);
        let mut content = column![row];
        if let Some((w, h)) = size {
            let scale = (360.0 / w as f32).min(200.0 / h as f32).min(1.0);
            let (width, height) = (w as f32 * scale, h as f32 * scale);
            if let Some(picture) = picture {
                content = content.push(
                    button(
                        image(&picture.handle)
                            .width(Length::Fill)
                            .height(height)
                            .content_fit(ContentFit::Contain),
                    )
                    .padding(0)
                    .width(width)
                    .on_press(Message::Image(Action::Expand(session, source.clone()))),
                );
            } else {
                content = content.push(space().height(height));
            }
        }
        sensor(content)
            .key((
                session,
                surface as usize,
                source.target.clone(),
                source.file.sha256.clone(),
                completed,
            ))
            .on_hide(Message::Image(Action::Hidden(
                session,
                surface,
                source.target.clone(),
            )))
            .on_show(move |_| Message::Image(Action::Visible(session, surface, source.clone())))
            .anticipate(100.0)
            .into()
    }

    pub(super) fn viewer<'a>(&'a self, copy: RoomFilesCopy) -> Option<Element<'a, Message>> {
        let (source, large) = self.viewer.as_ref()?;
        let mut panel = column![
            row![
                text(&source.file.name).width(Length::Fill),
                appearance::icon_button(
                    appearance::Icon::Close,
                    appearance::MUTED,
                    copy.close,
                    Some(Message::Close)
                )
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center)
        ]
        .spacing(8);
        panel = match large {
            Viewer::Ready(picture) => panel.push(
                image(&picture.handle)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Contain),
            ),
            Viewer::Loading => panel.push(container(text(copy.loading)).center(Length::Fill)),
            Viewer::Failed => panel.push(
                container(text(crate::localization::tr!(could_not_open_image)))
                    .center(Length::Fill),
            ),
        };
        Some(
            container(panel)
                .padding(12)
                .max_width(1120)
                .max_height(820)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(appearance::dialog)
                .into(),
        )
    }

    fn cache_texture(&mut self, source: Source, picture: Picture) {
        self.textures.push_back((source, picture));
        let mut pixels = 0;
        let keep = self
            .textures
            .iter()
            .rev()
            .take(MAX_INLINE_IMAGES)
            .take_while(|(_, picture)| {
                pixels += u64::from(picture.width) * u64::from(picture.height);
                pixels <= INLINE_PIXELS
            })
            .count();
        self.textures.drain(..self.textures.len() - keep);
    }

    pub(super) fn update(
        &mut self,
        action: Action,
        session: Option<SessionId>,
        backend: &dyn AttachmentImages,
    ) -> Task<Message> {
        match action {
            Action::Visible(id, surface, source) if Some(id) == session => {
                if let Some(position) = self.textures.iter().position(|(other, _)| other == &source)
                {
                    if let Some(entry) = self.textures.remove(position) {
                        self.textures.push_back(entry);
                    }
                } else if let Some(request) = self
                    .queue
                    .iter_mut()
                    .find(|request| request.source == source)
                {
                    request.visible[surface as usize] = true;
                } else if self.queue.len() < MAX_INLINE_IMAGES
                    && self.active.as_ref().is_none_or(|job| {
                        job.stale || job.size != ImageSize::Inline || job.source != source
                    })
                    && !self
                        .sizes
                        .get(&source.file.id)
                        .is_some_and(|(other, size)| other == &source && size.is_none())
                {
                    let mut visible = [false; 2];
                    visible[surface as usize] = true;
                    self.queue.push_back(PendingInline { source, visible });
                }
            }
            Action::Hidden(id, surface, target) if Some(id) == session => {
                self.hide(surface, |candidate| *candidate == target);
            }
            Action::Expand(id, source) if Some(id) == session => {
                self.viewer = Some((source, Viewer::Loading));
                self.expand = true;
            }
            Action::Loaded(ticket, picture) => {
                if self.active.as_ref().is_some_and(|job| job.ticket == ticket)
                    && let Some(Decode {
                        source,
                        size,
                        stale: false,
                        ..
                    }) = self.active.take()
                {
                    match size {
                        ImageSize::Viewer => {
                            if let Some((current, large)) = &mut self.viewer
                                && *current == source
                            {
                                *large = picture.map_or(Viewer::Failed, Viewer::Ready);
                            }
                        }
                        ImageSize::Inline => {
                            if !self.sizes.contains_key(&source.file.id) {
                                if self.size_order.len() >= 1024
                                    && let Some(old) = self.size_order.pop_front()
                                {
                                    self.sizes.remove(&old);
                                }
                                self.size_order.push_back(source.file.id.clone());
                            }
                            self.sizes.insert(
                                source.file.id.clone(),
                                (
                                    source.clone(),
                                    picture.as_ref().map(|pic| (pic.width, pic.height)),
                                ),
                            );
                            if let Some(picture) = picture {
                                self.cache_texture(source, picture);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if self.active.is_some() {
            return Task::none();
        }
        let (source, size) = if self.expand
            && let Some((source, _)) = &self.viewer
        {
            self.expand = false;
            (source.clone(), ImageSize::Viewer)
        } else if let Some(request) = self.queue.pop_front() {
            (request.source, ImageSize::Inline)
        } else {
            return Task::none();
        };
        let ticket = SessionId::unique();
        let load = backend.load(source.file.clone(), source.own, size);
        self.active = Some(Decode {
            ticket,
            source,
            size,
            stale: false,
        });
        Task::perform(load, move |pixels| {
            Message::Image(Action::Loaded(
                ticket,
                pixels.map(|p| Picture {
                    width: p.width,
                    height: p.height,
                    handle: image::Handle::from_rgba(p.width, p.height, p.rgba),
                }),
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::chat::{room_actions::MessageTarget, room_files::ImageLoad};

    struct PendingLoad;
    impl AttachmentImages for PendingLoad {
        fn load(&self, _: FileInfo, _: bool, _: ImageSize) -> ImageLoad {
            Box::pin(std::future::pending())
        }
    }

    fn source(i: usize) -> Source {
        Source {
            target: FileTarget {
                message: MessageTarget {
                    author_id: "peer".into(),
                    message_id: i.to_string(),
                },
                file_id: i.to_string(),
            },
            file: FileInfo {
                id: i.to_string(),
                name: "photo.png".into(),
                size: 100,
                sha256: "a".repeat(64),
            },
            own: false,
        }
    }

    fn picture(edge: u32) -> Picture {
        Picture {
            width: edge,
            height: edge,
            handle: image::Handle::from_rgba(1, 1, vec![0u8; 4]),
        }
    }

    #[test]
    fn deleted_or_scrolled_away_images_do_not_consume_the_decode_queue() {
        let session = SessionId::unique();
        let mut images = Images::default();
        for index in 0..3 {
            let _task = images.update(
                Action::Visible(session, Surface::Chat, source(index)),
                Some(session),
                &PendingLoad,
            );
        }
        let first = images.active.as_ref().unwrap().ticket;
        let _task = images.update(
            Action::Hidden(session, Surface::Chat, source(1).target),
            Some(session),
            &PendingLoad,
        );
        images.invalidate(|target| *target == source(0).target);
        let _task = images.update(
            Action::Loaded(first, Some(picture(10))),
            Some(session),
            &PendingLoad,
        );
        assert!(images.textures.is_empty());
        assert!(images.sizes.is_empty());
        assert_eq!(images.active.as_ref().unwrap().source, source(2));
        assert!(images.queue.is_empty());
    }

    #[test]
    fn closing_or_scrolling_one_view_keeps_the_other_views_image_queued() {
        for hide in [Surface::Chat, Surface::Catalog] {
            let session = SessionId::unique();
            let mut images = Images::default();
            for action in [
                Action::Visible(session, Surface::Chat, source(0)),
                Action::Visible(session, Surface::Chat, source(1)),
                Action::Visible(session, Surface::Catalog, source(1)),
                Action::Visible(session, Surface::Catalog, source(2)),
                Action::Hidden(session, hide, source(1).target),
            ] {
                let _task = images.update(action, Some(session), &PendingLoad);
            }
            if matches!(hide, Surface::Catalog) {
                images.hide(Surface::Catalog, |_| true);
                assert_eq!(images.queue.len(), 1);
            } else {
                assert_eq!(images.queue.len(), 2);
            }
            let first = images.active.as_ref().unwrap().ticket;
            let _task = images.update(
                Action::Loaded(first, Some(picture(10))),
                Some(session),
                &PendingLoad,
            );
            assert_eq!(images.active.as_ref().unwrap().source, source(1));
        }
    }

    #[test]
    fn loading_a_large_view_does_not_consume_the_inline_request() {
        let session = SessionId::unique();
        let mut images = Images::default();
        let _task = images.update(
            Action::Expand(session, source(1)),
            Some(session),
            &PendingLoad,
        );
        let first = images.active.as_ref().unwrap().ticket;
        let _task = images.update(
            Action::Visible(session, Surface::Chat, source(1)),
            Some(session),
            &PendingLoad,
        );
        images.close();
        let _task = images.update(
            Action::Loaded(first, Some(picture(50))),
            Some(session),
            &PendingLoad,
        );
        let inline = images.active.as_ref().unwrap();
        assert_eq!(inline.size, ImageSize::Inline);
        assert_eq!(inline.source, source(1));
        assert!(images.viewer.is_none());
    }

    #[test]
    fn texture_budget_allows_small_images_and_keeps_recently_viewed_ones() {
        let mut images = Images::default();
        for index in 0..80 {
            images.cache_texture(source(index), picture(40));
        }
        assert_eq!(images.textures.len(), MAX_INLINE_IMAGES);
        let id = SessionId::unique();
        let _task = images.update(
            Action::Visible(id, Surface::Chat, source(16)),
            Some(id),
            &PendingLoad,
        );
        images.cache_texture(source(80), picture(40));
        assert!(images.textures.iter().any(|(s, _)| *s == source(16)));
        assert!(!images.textures.iter().any(|(s, _)| *s == source(17)));
        for index in 81..101 {
            images.cache_texture(source(index), picture(480));
        }
        assert_eq!(images.textures.len(), 12);
    }
}
