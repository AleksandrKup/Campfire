use super::super::appearance;
use campfire_application::{
    desktop::DesktopUi,
    profile::{
        Workspace,
        game_activity::{Mode, Preferences},
        status::normalize_activity,
    },
};
use iced::{
    Element, Length, Task,
    widget::{button, column, container, radio, row, text, text_input},
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Copy)]
pub struct Copy {
    pub title: &'static str,
    pub hidden: &'static str,
    pub steam: &'static str,
    pub manual: &'static str,
    pub choose: &'static str,
    pub executable: &'static str,
    pub name: &'static str,
    pub remove: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub failed: &'static str,
    pub waiting: &'static str,
    pub unavailable: &'static str,
    pub invisible: &'static str,
    pub playing: fn(&str) -> String,
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Mode(Mode),
    Name(String),
    Choose,
    Picked(Option<PathBuf>),
    Remove,
    Save,
}

pub(super) struct Panel {
    saved: Preferences,
    draft: Preferences,
    picker: Arc<dyn DesktopUi>,
    picking: bool,
    saving: bool,
    feedback: Option<bool>,
    playing: Option<String>,
    probe_error: Option<String>,
}

impl Panel {
    pub(super) fn new(saved: Preferences, picker: Arc<dyn DesktopUi>) -> Self {
        Self {
            draft: saved.clone(),
            saved,
            picker,
            picking: false,
            saving: false,
            feedback: None,
            playing: None,
            probe_error: None,
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(super) fn set_playing(&mut self, playing: Option<String>, error: Option<String>) {
        self.playing = playing;
        self.probe_error = error;
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) {
        if let Some(result) = workspace.poll_game_activity_save() {
            self.saving = false;
            self.feedback = Some(result.is_ok());
            if result.is_ok() {
                self.saved.clone_from(&self.draft);
            }
        }
    }

    pub(super) fn update(
        &mut self,
        workspace: &mut impl Workspace,
        message: Message,
        copy: Copy,
    ) -> Task<Message> {
        if matches!(message, Message::Picked(_)) {
            self.picking = false;
        }
        if self.saving {
            return Task::none();
        }
        self.feedback = None;
        match message {
            Message::Mode(mode) => self.draft.mode = mode,
            Message::Name(name) => self.draft.name = name.chars().take(64).collect(),
            Message::Choose if !self.picking => {
                self.picking = true;
                let picker = self.picker.clone();
                let (send, receive) = iced::futures::channel::oneshot::channel();
                let _ = std::thread::Builder::new()
                    .name("campfire-game-picker".into())
                    .spawn(move || {
                        let _ = send.send(picker.pick_game(copy.choose, copy.executable));
                    });
                return Task::perform(async { receive.await.ok().flatten() }, Message::Picked);
            }
            Message::Picked(Some(path)) if path.to_str().is_some() => {
                self.draft.name =
                    normalize_activity(&path.file_stem().unwrap_or_default().to_string_lossy());
                self.draft.executable = Some(path);
            }
            Message::Picked(Some(_)) => self.feedback = Some(false),
            Message::Remove => self.draft = Preferences::default(),
            Message::Save if self.draft != self.saved => {
                self.draft.name = normalize_activity(&self.draft.name);
                self.saving = workspace.save_game_activity(self.draft.clone()).is_ok();
                if !self.saving {
                    self.feedback = Some(false);
                }
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn view(&self, copy: Copy, invisible: bool) -> Element<'_, Message> {
        let mode = Some(self.draft.mode);
        let mut content = column![
            text(copy.title).size(17),
            radio(copy.hidden, Mode::Hidden, mode, Message::Mode)
        ]
        .spacing(8);
        if cfg!(windows) {
            content = content.push(radio(copy.steam, Mode::Steam, mode, Message::Mode));
        }
        content = content.push(radio(copy.manual, Mode::SelectedGame, mode, Message::Mode));
        if self.draft.mode == Mode::SelectedGame {
            if let Some(path) = &self.draft.executable {
                content = content.push(
                    text(path.display().to_string())
                        .size(12)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }
            content = content
                .push(
                    row![
                        button(copy.choose).style(appearance::quiet).on_press_maybe(
                            (!self.picking && !self.saving).then_some(Message::Choose)
                        ),
                        button(copy.remove).style(appearance::quiet).on_press_maybe(
                            (self.draft.executable.is_some() && !self.saving)
                                .then_some(Message::Remove)
                        ),
                    ]
                    .spacing(6)
                    .wrap(),
                )
                .push(
                    text_input(copy.name, &self.draft.name)
                        .style(appearance::fields::text_input)
                        .padding(appearance::fields::FORM_PADDING)
                        .on_input_maybe((!self.saving).then_some(Message::Name))
                        .on_submit_maybe(
                            (!self.saving && !self.picking && self.draft != self.saved)
                                .then_some(Message::Save),
                        ),
                );
        }
        if self.saved.mode != Mode::Hidden {
            let label = if invisible {
                copy.invisible.into()
            } else if let Some(name) = &self.playing {
                (copy.playing)(name)
            } else if self.saved.mode == Mode::Steam && !cfg!(windows) {
                copy.unavailable.into()
            } else {
                copy.waiting.into()
            };
            content = content.push(text(label).size(13));
        }
        content = content.push(button(copy.save).style(appearance::accent).on_press_maybe(
            (!self.saving && !self.picking && self.draft != self.saved).then_some(Message::Save),
        ));
        if let Some(saved) = self.feedback {
            content = content.push(text(if saved { copy.saved } else { copy.failed }).size(13));
        }
        if let Some(error) = &self.probe_error {
            content = content.push(text(error).size(12).color(appearance::DANGER));
        }
        container(content).width(Length::Fill).into()
    }
}
