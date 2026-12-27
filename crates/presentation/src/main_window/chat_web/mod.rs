//! TEA state for links, bounded previews and the lifetime of the native YouTube player.
mod formatted;
mod selectable;
mod surface;
use super::appearance;
use crate::localization::tr;
use campfire_application::{
    chat::web::{
        ChatWeb, PlayerBounds, PlayerLayout, PlayerPage, PlayerProbe, PlayingVideo, VideoId,
        VideoPreview, WebError, WebLink,
    },
    profile::Language,
};
pub(super) use formatted::Formatted;
use iced::{
    Alignment, Element, Length, Subscription, Task, clipboard, time,
    widget::{button, column, container, image, row, sensor, stack, text, tooltip},
    window,
};
use std::{collections::VecDeque, sync::Arc, time::Duration};

#[derive(Debug, Clone)]
pub(super) enum Action {
    OpenLink(WebLink),
    LinkOpened(Result<(), WebError>),
    Copy(String),
    Visible(VideoId),
    Retry(VideoId),
    Preview(VideoId, Result<VideoPreview, WebError>),
    Play(VideoId),
    Prepared(u64, Result<Arc<dyn PlayerPage>, WebError>),
    Bound(
        u64,
        Result<(Arc<dyn PlayerPage>, PlayerLayout, f32), WebError>,
    ),
    Place(u64, PlayerBounds),
    OwnerScale(window::Id, f32),
    Poll(u64),
    Stopped(u64, Result<(), WebError>),
    CheckOwner(window::Id),
    OwnerMinimized(u64),
    Close,
}

struct Card {
    title: String,
    channel: String,
    cover: Option<image::Handle>,
}
#[derive(Clone)]
struct Probe {
    generation: u64,
    read: PlayerProbe,
}

impl std::hash::Hash for Probe {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.generation);
        std::ptr::hash(Arc::as_ptr(&self.read), state);
    }
}

impl Probe {
    fn check(&self) -> Option<Action> {
        match (self.read)() {
            Ok(true) => None,
            result => Some(Action::Stopped(self.generation, result.map(|_| ()))),
        }
    }
}

enum Player {
    Preparing,
    WaitingForBounds(Arc<dyn PlayerPage>),
    Playing(Box<dyn PlayingVideo>, PlayerLayout, Option<PlayerProbe>),
    Failed(WebError),
}

pub(super) struct Panel {
    web: Arc<dyn ChatWeb>,
    previews: VecDeque<(VideoId, Option<Card>)>,
    pending: VecDeque<VideoId>,
    active: Vec<VideoId>,
    player: Option<Player>,
    generation: u64,
    system_scale: f32,
}
impl Panel {
    pub(super) fn new(web: Arc<dyn ChatWeb>) -> Self {
        Self {
            web,
            previews: VecDeque::new(),
            pending: VecDeque::new(),
            active: Vec::new(),
            player: None,
            generation: 0,
            system_scale: 1.0,
        }
    }
    pub(super) fn close(&mut self) {
        self.player = None;
    }
    pub(super) fn is_open(&self) -> bool {
        self.player.is_some()
    }
    pub(super) fn subscription(&self, owner: Option<window::Id>) -> Subscription<Action> {
        let Some(Player::Playing(_, _, probe)) = &self.player else {
            return Subscription::none();
        };
        let clock = time::every(Duration::from_millis(16));
        let generation = self.generation;
        let pump = match probe {
            Some(read) => clock
                .with(Probe {
                    generation,
                    read: read.clone(),
                })
                .filter_map(|(probe, _)| probe.check()),
            // GTK iteration must run on its owning thread.
            None => clock
                .with(generation)
                .map(|(generation, _)| Action::Poll(generation)),
        };
        match owner {
            Some(owner) => Subscription::batch([
                pump,
                time::every(Duration::from_millis(500))
                    .with(owner)
                    .map(|(owner, _)| Action::CheckOwner(owner)),
            ]),
            None => pump,
        }
    }

    fn start_next_preview(&mut self) -> Task<Action> {
        if self.active.len() >= 2 {
            return Task::none();
        }
        let Some(id) = self.pending.pop_front() else {
            return Task::none();
        };
        self.active.push(id);
        Task::perform(self.web.preview(id), move |result| {
            Action::Preview(id, result)
        })
    }

    pub(super) fn update(
        &mut self,
        action: Action,
        owner: Option<window::Id>,
        language: Language,
    ) -> Task<Action> {
        match action {
            Action::Copy(code) => return clipboard::write(code),
            Action::OpenLink(link) => {
                return Task::perform(self.web.open_link(link), Action::LinkOpened);
            }
            Action::LinkOpened(Err(error)) => self.player = Some(Player::Failed(error)),
            Action::LinkOpened(Ok(())) => {}
            Action::Visible(id) | Action::Retry(id) => {
                if matches!(action, Action::Retry(_)) {
                    self.previews.retain(|(key, _)| *key != id);
                }
                if self.pending.len() < 24
                    && !self.previews.iter().any(|(key, _)| *key == id)
                    && !self.pending.contains(&id)
                    && !self.active.contains(&id)
                {
                    self.pending.push_back(id);
                    return self.start_next_preview();
                }
            }
            Action::Preview(id, result) => {
                self.active.retain(|active| *active != id);
                if self.previews.len() == 24 {
                    self.previews.pop_front();
                }
                self.previews.push_back((
                    id,
                    result.ok().map(|preview| Card {
                        title: preview.title,
                        channel: preview.channel,
                        cover: preview
                            .cover
                            .map(|c| image::Handle::from_rgba(c.width, c.height, c.rgba)),
                    }),
                ));
                return self.start_next_preview();
            }
            Action::Play(id) => {
                self.generation = self.generation.wrapping_add(1);
                let generation = self.generation;
                self.player = Some(Player::Preparing);
                return Task::perform(self.web.prepare_player(id, language), move |result| {
                    Action::Prepared(generation, result)
                });
            }
            Action::Prepared(generation, result) if self.preparing(generation) => {
                match (result, owner) {
                    (Ok(page), Some(id)) => {
                        return window::run(id, move |window| {
                            let handle = window.window_handle().map_err(|_| WebError::Player)?;
                            let layout = page.bind(handle)?;
                            Ok((page, layout))
                        })
                        .then(move |bound| match bound {
                            Ok((page, layout)) => window::scale_factor(id).map(move |scale| {
                                Action::Bound(generation, Ok((page.clone(), layout, scale)))
                            }),
                            Err(error) => Task::done(Action::Bound(generation, Err(error))),
                        });
                    }
                    _ => self.player = Some(Player::Failed(WebError::Player)),
                }
            }
            Action::Bound(generation, result) if self.preparing(generation) => {
                self.player = Some(match result {
                    Ok((page, PlayerLayout::Embedded, scale)) => {
                        self.system_scale = scale;
                        Player::WaitingForBounds(page)
                    }
                    Ok((page, PlayerLayout::SeparateWindow, _)) => start(
                        page,
                        PlayerLayout::SeparateWindow,
                        PlayerBounds {
                            x: 0,
                            y: 0,
                            width: 780,
                            height: 440,
                        },
                    ),
                    Err(error) => Player::Failed(error),
                });
            }
            Action::Place(generation, bounds) if self.generation == generation => {
                match &self.player {
                    Some(Player::WaitingForBounds(page)) => {
                        self.player = Some(start(page.clone(), PlayerLayout::Embedded, bounds));
                    }
                    Some(Player::Playing(view, PlayerLayout::Embedded, _)) => {
                        if let Err(error) = view.place(bounds) {
                            self.player = Some(Player::Failed(error));
                        }
                    }
                    _ => {}
                }
            }
            Action::OwnerScale(id, scale) if owner == Some(id) => self.system_scale = scale,
            Action::Prepared(..)
            | Action::Bound(..)
            | Action::Place(..)
            | Action::OwnerScale(..) => {}
            Action::Poll(generation) if generation == self.generation => {
                if let Some(Player::Playing(view, _, None)) = &mut self.player {
                    match view.poll() {
                        Ok(true) => {}
                        Ok(false) => self.close(),
                        Err(error) => self.player = Some(Player::Failed(error)),
                    }
                }
            }
            Action::Stopped(generation, result)
                if generation == self.generation
                    && matches!(self.player, Some(Player::Playing(..))) =>
            {
                match result {
                    Ok(()) => self.close(),
                    Err(error) => self.player = Some(Player::Failed(error)),
                }
            }
            Action::Stopped(..) | Action::Poll(_) => {}
            Action::CheckOwner(owner) => {
                let generation = self.generation;
                return window::is_minimized(owner).then(move |minimized| {
                    if minimized == Some(true) {
                        Task::done(Action::OwnerMinimized(generation))
                    } else {
                        Task::none()
                    }
                });
            }
            Action::OwnerMinimized(generation) if self.generation == generation => self.close(),
            Action::OwnerMinimized(_) => {}
            Action::Close => self.close(),
        }
        Task::none()
    }

    fn preparing(&self, generation: u64) -> bool {
        self.generation == generation && matches!(self.player, Some(Player::Preparing))
    }

    fn card(&self, id: VideoId) -> Element<'_, Action> {
        let cached = self.previews.iter().find(|(key, _)| *key == id);
        let card = cached.and_then(|(_, card)| card.as_ref());
        let cover = card.and_then(|card| card.cover.as_ref());
        let mut layers = stack![];
        if let Some(cover) = cover {
            layers = layers.push(
                image(cover.clone())
                    .content_fit(iced::ContentFit::Contain)
                    .width(Length::Fill)
                    .height(Length::Fill),
            );
        }
        layers = layers.push(
            container(container(text("▶").size(25)).center(48).style(|theme| {
                let face = appearance::accent(theme, button::Status::Active);
                container::Style {
                    text_color: Some(face.text_color),
                    background: face.background,
                    border: face.border,
                    shadow: face.shadow,
                    ..container::Style::default()
                }
            }))
            .center(Length::Fill),
        );
        let launch = tooltip(
            button(layers.width(Length::Fill).height(174))
                .style(appearance::quiet)
                .padding(0)
                .on_press(Action::Play(id)),
            text(tr!(play_video_in_chat)),
            tooltip::Position::Bottom,
        );
        let heading = if matches!(cached, Some((_, None))) {
            column![
                text(tr!(youtube_preview_unavailable)).size(13),
                button(tr!(retry_youtube_preview))
                    .style(appearance::quiet)
                    .on_press(Action::Retry(id))
            ]
        } else {
            column![
                text(
                    card.filter(|c| !c.channel.is_empty())
                        .map_or("YouTube", |c| c.channel.as_str())
                )
                .size(12)
                .height(18)
                .wrapping(text::Wrapping::None),
                text(card.map_or("", |c| c.title.as_str()))
                    .size(15)
                    .height(38)
            ]
        }
        .height(58)
        .clip(true);
        let body = column![heading, launch].spacing(4);
        sensor(
            container(body)
                .max_width(322)
                .padding(6)
                .style(|theme| appearance::card(theme, 8.0)),
        )
        .key(id)
        .on_show(move |_| Action::Visible(id))
        .into()
    }

    pub(super) fn dialog(&self, zoom: f32) -> Option<Element<'_, Action>> {
        let player = self.player.as_ref()?;
        let title = if matches!(player, Player::Failed(WebError::Browser)) {
            tr!(iced_open_link)
        } else {
            "YouTube"
        };
        let mut body = column![
            row![
                text(title).size(19).width(Length::Fill),
                appearance::icon_button(
                    appearance::Icon::Close,
                    appearance::MUTED,
                    tr!(close),
                    Some(Action::Close),
                )
            ]
            .align_y(Alignment::Center)
        ]
        .spacing(12);
        match player {
            Player::Failed(WebError::Browser) => body = body.push(text(tr!(iced_chat_link_failed))),
            Player::Failed(_) => body = body.push(text(tr!(youtube_player_unavailable))),
            Player::Preparing => body = body.push(text(tr!(iced_youtube_loading))),
            Player::WaitingForBounds(_) | Player::Playing(_, PlayerLayout::Embedded, _) => {
                body = body.push(surface::surface(self.generation, self.system_scale * zoom));
                return Some(
                    container(body)
                        .width(Length::Fill)
                        .max_width(820)
                        .height(Length::Fill)
                        .max_height(520)
                        .padding(16)
                        .style(appearance::dialog)
                        .into(),
                );
            }
            Player::Playing(_, PlayerLayout::SeparateWindow, _) => {}
        }
        Some(
            container(body)
                .max_width(480)
                .padding(16)
                .style(appearance::dialog)
                .into(),
        )
    }
}

fn start(page: Arc<dyn PlayerPage>, layout: PlayerLayout, bounds: PlayerBounds) -> Player {
    match page.show(bounds) {
        Ok(view) => {
            let probe = view.background_probe();
            Player::Playing(view, layout, probe)
        }
        Err(error) => Player::Failed(error),
    }
}

#[cfg(test)]
#[test]
fn unchanged_playback_does_not_send_window_events() {
    let mut probe = Probe {
        generation: 7,
        read: Arc::new(|| Ok(true)),
    };
    assert!((0..600).all(|_| probe.check().is_none()));
    probe.read = Arc::new(|| Ok(false));
    assert!(matches!(probe.check(), Some(Action::Stopped(7, Ok(())))));
    probe.read = Arc::new(|| Err(WebError::Player));
    assert!(matches!(
        probe.check(),
        Some(Action::Stopped(7, Err(WebError::Player)))
    ));
}
