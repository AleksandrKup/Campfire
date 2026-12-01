use super::{appearance, caption};
use campfire_application::{
    chat::{
        MediaKind,
        media::{ChatMedia, Library},
    },
    session::SessionId,
};
use iced::{
    ContentFit, Element, Task,
    widget::{container, image, sensor, text, tooltip},
};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

const MAX_INLINE_IMAGES: usize = 64;

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Visible(SessionId, Arc<ChatMedia>),
    Hidden(SessionId, usize),
    Loaded(SessionId, Option<image::Handle>),
}

#[derive(Default)]
pub(super) struct Images {
    handles: HashMap<usize, (Arc<ChatMedia>, Option<image::Handle>)>,
    order: VecDeque<usize>,
    queue: VecDeque<Decode>,
    pending: Option<Decode>,
}

struct Decode {
    session: SessionId,
    media: Arc<ChatMedia>,
}

fn key(media: &Arc<ChatMedia>) -> usize {
    Arc::as_ptr(media) as usize
}

impl Images {
    pub(super) fn reset(&mut self) {
        self.handles.clear();
        self.order.clear();
        self.queue.clear();
    }

    pub(super) fn view<'a>(
        &'a self,
        session: SessionId,
        media: &'a Arc<ChatMedia>,
    ) -> Element<'a, Message> {
        let identity = key(media);
        let size = match media.kind() {
            MediaKind::Emoji => 32.0,
            MediaKind::Sticker => 148.0,
        };
        let fallback = || text(caption(media)).size(13).color(appearance::MUTED);
        match self.handles.get(&identity) {
            Some((_, Some(handle))) => tooltip(
                image(handle.clone())
                    .width(size)
                    .height(size)
                    .content_fit(ContentFit::Contain),
                fallback(),
                tooltip::Position::Top,
            )
            .style(|theme| appearance::card(theme, 8.0))
            .into(),
            Some((_, None)) => container(fallback()).height(size).into(),
            None => sensor(container(fallback()).height(size))
                .key((session, identity))
                .anticipate(60)
                .on_show(move |_| Message::Visible(session, media.clone()))
                .on_hide(Message::Hidden(session, identity))
                .into(),
        }
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        session: Option<SessionId>,
        backend: &dyn Library,
    ) -> Task<Message> {
        match message {
            Message::Visible(room, media) if Some(room) == session => {
                let identity = key(&media);
                if self.queue.len() < MAX_INLINE_IMAGES
                    && !self.handles.contains_key(&identity)
                    && !self.queue.iter().any(|job| Arc::ptr_eq(&job.media, &media))
                    && self
                        .pending
                        .as_ref()
                        .is_none_or(|job| !Arc::ptr_eq(&job.media, &media))
                {
                    self.queue.push_back(Decode {
                        session: room,
                        media,
                    });
                }
            }
            Message::Hidden(room, identity) if Some(room) == session => {
                self.queue.retain(|job| key(&job.media) != identity);
            }
            Message::Loaded(room, handle) => {
                if let Some(job) = self.pending.take()
                    && Some(room) == session
                {
                    if self.order.len() == MAX_INLINE_IMAGES
                        && let Some(oldest) = self.order.pop_front()
                    {
                        self.handles.remove(&oldest);
                    }
                    let identity = key(&job.media);
                    self.order.push_back(identity);
                    self.handles.insert(identity, (job.media, handle));
                }
            }
            _ => {}
        }
        if self.pending.is_some() {
            return Task::none();
        }
        let Some(job) = self.queue.pop_front() else {
            return Task::none();
        };
        let room = job.session;
        let work = backend.message_image(job.media.clone());
        self.pending = Some(job);
        Task::perform(work, move |pixels| {
            let handle = pixels
                .map(|pixels| image::Handle::from_rgba(pixels.width, pixels.height, pixels.rgba));
            Message::Loaded(room, handle)
        })
    }
}
