//! Keep the measured inline size when a clipped image releases its GPU texture.
use super::{FileInfo, Message, RoomFilesCopy, SessionId, appearance};
use campfire_application::chat::room_files::{AttachmentImages, FileTarget, ImageSize};
use iced::{
    ContentFit, Element, Length, Task,
    widget::{button, column, container, image, row, sensor, space, text},
};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::main_window) struct Source {
    pub(super) target: FileTarget,
    pub(super) file: FileInfo,
    pub(super) own: bool,
}
#[derive(Clone, Debug)]
pub(in crate::main_window) enum Action {
    Visible(SessionId, Source),
    Expand(SessionId, Source),
    Loaded(SessionId, Option<Picture>),
    Hidden,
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
    queue: VecDeque<Source>,
    active: Option<Decode>,
    viewer: Option<(Source, Viewer)>,
    expand: bool,
}
enum Viewer {
    Loading,
    Ready(Picture),
    Failed,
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
    pub(super) fn invalidate(&mut self, predicate: impl Fn(&FileTarget) -> bool) {
        self.textures
            .retain(|(source, _)| !predicate(&source.target));
        self.sizes
            .retain(|_, (source, _)| !predicate(&source.target));
        self.size_order.retain(|id| self.sizes.contains_key(id));
        self.queue.retain(|source| !predicate(&source.target));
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
                source.target.clone(),
                source.file.sha256.clone(),
                completed,
            ))
            .on_show(move |_| Message::Image(Action::Visible(session, source.clone())))
            .on_hide(Message::Image(Action::Hidden))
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

    pub(super) fn update(
        &mut self,
        action: Action,
        session: Option<SessionId>,
        backend: &dyn AttachmentImages,
    ) -> Task<Message> {
        match action {
            Action::Visible(id, source) if Some(id) == session => {
                if self.queue.len() < 64
                    && !self.queue.contains(&source)
                    && self
                        .active
                        .as_ref()
                        .is_none_or(|job| job.stale || job.source != source)
                    && !self.textures.iter().any(|(other, _)| other == &source)
                    && !self
                        .sizes
                        .get(&source.file.id)
                        .is_some_and(|(other, size)| other == &source && size.is_none())
                {
                    self.queue.push_back(source);
                }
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
                                if self.textures.len() >= 12 {
                                    self.textures.pop_front();
                                }
                                self.textures.push_back((source, picture));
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
        } else if let Some(source) = self.queue.pop_front() {
            (source, ImageSize::Inline)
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
