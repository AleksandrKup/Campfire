use crate::{WindowActivation, WindowActivationEvent, main_window::appearance};
use campfire_application::profile::{
    Language, Preferences, StartupNotice, Store, preferences::Appearance,
};
use iced::widget::{Id, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Task, window};

const NAME_FIELD_ID: &str = "profile-name";

/// Localized labels and feedback for the shared profile form.
#[derive(Clone, Copy)]
pub struct ProfileCopy {
    pub title: &'static str,
    pub name: &'static str,
    pub name_placeholder: &'static str,
    pub language: &'static str,
    pub language_name: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
}

/// Run the standalone profile editor with the supplied profile storage port.
pub fn run_profile_editor<Repository>(
    initial: Preferences,
    store: Repository,
    copy: [ProfileCopy; 2],
    saved_appearance: Appearance,
    notice: Option<StartupNotice>,
    activation: WindowActivation,
) -> iced::Result
where
    Repository: Store + Clone + Send + 'static,
{
    appearance::configure_system_fonts();
    let theme = appearance::theme(saved_appearance);
    iced::application(
        move || Desktop {
            model: Model::new(initial.clone(), copy, notice),
            store: store.clone(),
            activation: activation.clone(),
        },
        update,
        desktop_view,
    )
    .title(|desktop: &Desktop<Repository>| desktop.model.form.copy().title.to_owned())
    .theme(move |_: &Desktop<Repository>| theme.clone())
    .window(window::Settings {
        size: iced::Size::new(520.0, 320.0),
        min_size: Some(iced::Size::new(440.0, 290.0)),
        exit_on_close_request: false,
        ..Default::default()
    })
    .subscription(|desktop: &Desktop<Repository>| {
        iced::Subscription::batch([
            window::close_requests().map(Message::CloseRequested),
            desktop.activation.subscription().map(Message::Activation),
        ])
    })
    .run()
}

struct Desktop<Repository> {
    model: Model,
    store: Repository,
    activation: WindowActivation,
}

struct Model {
    form: Form,
    notice: Option<StartupNotice>,
    close_after_save: Option<window::Id>,
    window: Option<window::Id>,
}

impl Model {
    fn new(initial: Preferences, copy: [ProfileCopy; 2], notice: Option<StartupNotice>) -> Self {
        Self {
            form: Form::new(initial, copy),
            notice,
            close_after_save: None,
            window: None,
        }
    }
}

/// Profile drafts and save feedback shared by the window and the embedded editor.
pub(crate) struct Form {
    draft: Preferences,
    saved: Preferences,
    copy: [ProfileCopy; 2],
    status: Status,
}

impl Form {
    pub(crate) fn new(initial: Preferences, copy: [ProfileCopy; 2]) -> Self {
        Self {
            draft: initial.clone(),
            saved: initial,
            copy,
            status: Status::Editing,
        }
    }

    fn copy(&self) -> ProfileCopy {
        match self.draft.language {
            Language::Russian => self.copy[0],
            Language::English => self.copy[1],
        }
    }

    fn can_save(&self) -> bool {
        !self.is_saving() && self.draft != self.saved
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.status == Status::Saving
    }

    pub(crate) fn saved_language(&self) -> Language {
        self.saved.language
    }

    pub(crate) fn saved_name(&self) -> &str {
        &self.saved.name
    }

    pub(crate) fn draft(&self) -> &Preferences {
        &self.draft
    }

    pub(crate) fn reset_draft(&mut self) {
        if !self.is_saving() {
            self.draft.clone_from(&self.saved);
            self.status = Status::Editing;
        }
    }

    pub(crate) fn update(&mut self, message: FormMessage) -> Option<Preferences> {
        if self.is_saving() {
            return None;
        }
        match message {
            FormMessage::NameChanged(name) => {
                self.draft.rename(name);
                self.status = Status::Editing;
            }
            FormMessage::LanguageSelected(language) => {
                self.draft.language = language;
                self.status = Status::Editing;
            }
            FormMessage::Save if self.can_save() => {
                self.status = Status::Saving;
                return Some(self.draft.clone());
            }
            FormMessage::Save => {}
        }
        None
    }

    /// Returns whether a pending save consumed the completion.
    pub(crate) fn complete_save(&mut self, success: bool) -> bool {
        if !self.is_saving() {
            return false;
        }
        self.status = if success {
            self.saved.clone_from(&self.draft);
            Status::Saved
        } else {
            Status::SaveFailed
        };
        true
    }

    pub(crate) fn view(&self) -> Element<'_, FormMessage> {
        let copy = self.copy();
        let editable = !self.is_saving();
        let save = self.can_save().then_some(FormMessage::Save);
        let name_input = text_input(copy.name_placeholder, &self.draft.name)
            .id(Id::new(NAME_FIELD_ID))
            .style(appearance::fields::text_input)
            .padding(appearance::fields::FORM_PADDING)
            .on_input_maybe(editable.then_some(FormMessage::NameChanged))
            .on_submit_maybe(save.clone());
        let languages = row([
            button(self.copy[0].language_name)
                .style(if self.draft.language == Language::Russian {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .padding([6, 10])
                .on_press_maybe(
                    (editable && self.draft.language != Language::Russian)
                        .then_some(FormMessage::LanguageSelected(Language::Russian)),
                )
                .into(),
            button(self.copy[1].language_name)
                .style(if self.draft.language == Language::English {
                    appearance::selected_tab
                } else {
                    appearance::quiet
                })
                .padding([6, 10])
                .on_press_maybe(
                    (editable && self.draft.language != Language::English)
                        .then_some(FormMessage::LanguageSelected(Language::English)),
                )
                .into(),
        ])
        .spacing(8);
        let mut actions = row![
            button(copy.save)
                .style(appearance::accent)
                .padding([8, 14])
                .on_press_maybe(save)
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        match self.status {
            Status::Saved => actions = actions.push(text(copy.saved).color(appearance::ONLINE)),
            Status::SaveFailed => {
                actions = actions.push(text(copy.save_failed).color(appearance::DANGER));
            }
            _ => {}
        }
        column![
            text(copy.title).size(21),
            text(copy.name),
            name_input,
            text(copy.language),
            languages,
            actions,
        ]
        .spacing(8)
        .into()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Editing,
    Saving,
    Saved,
    SaveFailed,
}

#[derive(Clone, Debug)]
pub(crate) enum FormMessage {
    NameChanged(String),
    LanguageSelected(Language),
    Save,
}

pub(crate) fn focus<Message: 'static>() -> Task<Message> {
    iced::widget::operation::focus(Id::new(NAME_FIELD_ID))
}

#[derive(Clone, Debug)]
enum Message {
    Form(FormMessage),
    Saved(bool),
    CloseRequested(window::Id),
    Activation(WindowActivationEvent),
}

enum Effect {
    Save(Preferences),
    Close(window::Id),
    AttachActivation(window::Id),
    RestoreWindow(window::Id),
}

fn update<Repository>(desktop: &mut Desktop<Repository>, message: Message) -> Task<Message>
where
    Repository: Store + Clone + Send + 'static,
{
    match transition(&mut desktop.model, message) {
        Some(Effect::Save(draft)) => {
            let store = desktop.store.clone();
            Task::perform(async move { store.save(draft).is_ok() }, Message::Saved)
        }
        Some(Effect::Close(window)) => window::close(window),
        Some(Effect::AttachActivation(window)) => desktop.activation.attach(window),
        Some(Effect::RestoreWindow(window)) => WindowActivation::restore(window),
        None => Task::none(),
    }
}

fn transition(state: &mut Model, message: Message) -> Option<Effect> {
    match message {
        Message::Form(message) => return state.form.update(message).map(Effect::Save),
        Message::Saved(success) if state.form.complete_save(success) => {
            if let Some(window) = state.close_after_save.take()
                && success
            {
                return Some(Effect::Close(window));
            }
        }
        Message::Activation(WindowActivationEvent::Opened(window)) => {
            state.window = Some(window);
            return Some(Effect::AttachActivation(window));
        }
        Message::Activation(WindowActivationEvent::Requested) => {
            return state.window.map(Effect::RestoreWindow);
        }
        Message::CloseRequested(window) => {
            if !state.form.is_saving() {
                return Some(Effect::Close(window));
            }
            state.close_after_save = Some(window);
        }
        _ => {}
    }
    None
}

fn desktop_view<Repository>(desktop: &Desktop<Repository>) -> Element<'_, Message> {
    let state = &desktop.model;
    let mut form = column![state.form.view().map(Message::Form)].spacing(12);
    if let Some(notice) = state.notice {
        form = form.push(text(crate::localization::startup_notice_in_language(
            notice,
            state.form.draft.language,
        )));
    }
    container(
        container(scrollable(form).style(appearance::fields::scrollable))
            .width(Length::Fill)
            .max_width(432)
            .padding(16)
            .style(appearance::dialog),
    )
    .padding(12)
    .center(Length::Fill)
    .style(appearance::workspace)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        let copy = ProfileCopy {
            title: "",
            name: "",
            name_placeholder: "",
            language: "",
            language_name: "",
            save: "",
            saved: "",
            save_failed: "",
        };
        Model::new(
            Preferences {
                name: "Campfire".into(),
                language: Language::Russian,
            },
            [copy; 2],
            None,
        )
    }

    #[test]
    fn saving_keeps_one_snapshot_and_closes_only_after_a_successful_retry() {
        let mut model = model();
        let window = window::Id::unique();
        transition(
            &mut model,
            Message::Form(FormMessage::LanguageSelected(Language::English)),
        );
        transition(
            &mut model,
            Message::Form(FormMessage::NameChanged("Костёр".into())),
        );
        let expected = Preferences {
            name: "Костёр".into(),
            language: Language::English,
        };
        assert!(matches!(
            transition(&mut model, Message::Form(FormMessage::Save)),
            Some(Effect::Save(draft)) if draft == expected
        ));
        assert!(
            transition(
                &mut model,
                Message::Form(FormMessage::NameChanged("Other".into()))
            )
            .is_none()
        );
        assert!(transition(&mut model, Message::Form(FormMessage::Save)).is_none());
        assert!(transition(&mut model, Message::CloseRequested(window)).is_none());

        assert!(transition(&mut model, Message::Saved(false)).is_none());
        assert!(model.close_after_save.is_none());
        assert!(model.form.can_save());
        assert_eq!(model.form.saved.name, "Campfire");
        assert_eq!(model.form.saved_language(), Language::Russian);

        assert!(matches!(
            transition(&mut model, Message::Form(FormMessage::Save)),
            Some(Effect::Save(draft)) if draft == expected
        ));
        let retry_window = window::Id::unique();
        assert!(transition(&mut model, Message::CloseRequested(retry_window)).is_none());
        assert!(matches!(
            transition(&mut model, Message::Saved(true)),
            Some(Effect::Close(id)) if id == retry_window
        ));
        assert_eq!(model.form.saved, expected);
    }

    #[test]
    fn embedded_form_can_discard_a_draft_and_ignores_unrequested_completions() {
        let mut model = model();
        let form = &mut model.form;
        form.update(FormMessage::LanguageSelected(Language::English));
        assert_eq!(form.saved_language(), Language::Russian);
        assert!(!form.complete_save(true));
        form.reset_draft();
        assert!(!form.can_save());
        assert_eq!(form.draft.language, Language::Russian);
    }
}
