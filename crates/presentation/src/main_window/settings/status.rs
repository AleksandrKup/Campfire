use super::super::appearance;
use campfire_application::profile::{
    Workspace,
    status::{Mode, Preferences, normalize_text},
};
use iced::{
    Element, Length,
    widget::{button, column, container, pick_list, text, text_input},
};

#[derive(Clone, Copy)]
pub struct StatusCopy {
    pub title: &'static str,
    pub modes: [&'static str; 4],
    pub custom: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
}

impl StatusCopy {
    pub(in crate::main_window) fn mode(self, mode: Mode) -> &'static str {
        self.modes[match mode {
            Mode::Online => 0,
            Mode::Away => 1,
            Mode::DoNotDisturb => 2,
            Mode::Invisible => 3,
        }]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ModeChoice(Mode, &'static str);

impl std::fmt::Display for ModeChoice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.1)
    }
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    ModeChanged(Mode),
    TextChanged(String),
    Save,
}

pub(super) struct Panel {
    saved: Preferences,
    draft: Preferences,
    saving: bool,
    feedback: Option<bool>,
}

impl Panel {
    pub(super) fn new(initial: Preferences) -> Self {
        Self {
            draft: initial.clone(),
            saved: initial,
            saving: false,
            feedback: None,
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(super) fn mode(&self) -> Mode {
        self.saved.mode
    }

    pub(super) fn saved_text(&self) -> &str {
        &self.saved.text
    }

    pub(super) fn set_mode(&mut self, workspace: &mut impl Workspace, mode: Mode) {
        if self.saving || self.saved.mode == mode {
            return;
        }
        self.draft.clone_from(&self.saved);
        self.draft.mode = mode;
        self.update(workspace, Message::Save);
    }

    pub(super) fn reset(&mut self) {
        if !self.saving {
            self.draft.clone_from(&self.saved);
            self.feedback = None;
        }
    }

    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) {
        if let Some(result) = workspace.poll_status_save() {
            self.saving = false;
            self.feedback = Some(result.is_ok());
            if result.is_ok() {
                self.saved.clone_from(&self.draft);
            }
        }
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        if self.saving {
            return;
        }
        self.feedback = None;
        match message {
            Message::ModeChanged(mode) => self.draft.mode = mode,
            Message::TextChanged(text) => self.draft.text = text,
            Message::Save if self.draft != self.saved => {
                self.draft.text = normalize_text(&self.draft.text);
                self.saving = workspace.save_status(self.draft.clone()).is_ok();
                if !self.saving {
                    self.feedback = Some(false);
                }
            }
            Message::Save => {}
        }
    }

    pub(super) fn view(&self, copy: StatusCopy) -> Element<'_, Message> {
        let choices = Mode::ALL.map(|mode| ModeChoice(mode, copy.mode(mode)));
        let selected = ModeChoice(self.draft.mode, copy.mode(self.draft.mode));
        let mut fields = column![
            text(copy.title).size(17),
            pick_list(choices, Some(selected), |choice| Message::ModeChanged(
                choice.0
            ))
            .style(appearance::fields::pick_list)
            .padding(appearance::fields::FORM_PADDING)
            .menu_style(appearance::fields::pick_menu),
            text_input(copy.custom, &self.draft.text)
                .style(appearance::fields::text_input)
                .padding(appearance::fields::FORM_PADDING)
                .on_input_maybe((!self.saving).then_some(Message::TextChanged))
                .on_submit_maybe(
                    (!self.saving && self.draft != self.saved).then_some(Message::Save),
                ),
            button(copy.save).style(appearance::accent).on_press_maybe(
                (!self.saving && self.draft != self.saved).then_some(Message::Save)
            ),
        ]
        .spacing(9);
        if let Some(saved) = self.feedback {
            fields = fields.push(text(if saved { copy.saved } else { copy.save_failed }).size(13));
        }
        container(fields).width(Length::Fill).into()
    }
}
