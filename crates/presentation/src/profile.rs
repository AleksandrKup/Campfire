use crate::{WindowActivation, WindowActivationEvent};
use campfire_application::profile::{Language, Preferences, Store};
use iced::widget::{button, column, container, row, text, text_input};
use iced::{Element, Task, window};

#[derive(Clone, Copy)]
pub struct ProfileCopy {
    pub title: &'static str,
    pub name: &'static str,
    pub name_placeholder: &'static str,
    pub language: &'static str,
    pub save: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
}

pub fn run_profile_editor<Repository>(
    initial: Preferences,
    store: Repository,
    copy: [ProfileCopy; 2],
    notice: Option<String>,
    activation: WindowActivation,
) -> iced::Result
where
    Repository: Store + Clone + Send + 'static,
{
    iced::application(
        move || Desktop {
            model: Model::new(initial.clone(), copy, notice.clone()),
            store: store.clone(),
            activation: activation.clone(),
        },
        update,
        desktop_view,
    )
    .title(|desktop: &Desktop<Repository>| desktop.model.copy().title.to_owned())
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
    draft: Preferences,
    saved: Preferences,
    copy: [ProfileCopy; 2],
    notice: Option<String>,
    status: Status,
    close_after_save: Option<window::Id>,
    window: Option<window::Id>,
}

impl Model {
    fn new(initial: Preferences, copy: [ProfileCopy; 2], notice: Option<String>) -> Self {
        Self {
            draft: initial.clone(),
            saved: initial,
            copy,
            notice,
            status: Status::Editing,
            close_after_save: None,
            window: None,
        }
    }

    fn copy(&self) -> ProfileCopy {
        match self.draft.language {
            Language::Russian => self.copy[0],
            Language::English => self.copy[1],
        }
    }

    fn can_save(&self) -> bool {
        self.status != Status::Saving && self.draft != self.saved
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
enum Message {
    NameChanged(String),
    LanguageSelected(Language),
    Save,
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
        Message::NameChanged(name) if state.status != Status::Saving => {
            state.draft.rename(name);
            state.status = Status::Editing;
        }
        Message::LanguageSelected(language) if state.status != Status::Saving => {
            state.draft.language = language;
            state.status = Status::Editing;
        }
        Message::Save if state.can_save() => {
            state.status = Status::Saving;
            return Some(Effect::Save(state.draft.clone()));
        }
        Message::Saved(success) if state.status == Status::Saving => {
            state.status = if success {
                state.saved.clone_from(&state.draft);
                Status::Saved
            } else {
                Status::SaveFailed
            };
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
            if state.status != Status::Saving {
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
    let copy = state.copy();
    let editable = state.status != Status::Saving;
    let name_input = text_input(copy.name_placeholder, &state.draft.name)
        .on_input_maybe(editable.then_some(Message::NameChanged));
    let languages = row([
        button("Русский")
            .on_press_maybe(
                (editable && state.draft.language != Language::Russian)
                    .then_some(Message::LanguageSelected(Language::Russian)),
            )
            .into(),
        button("English")
            .on_press_maybe(
                (editable && state.draft.language != Language::English)
                    .then_some(Message::LanguageSelected(Language::English)),
            )
            .into(),
    ])
    .spacing(8);
    let mut form = column![
        text(copy.title).size(25),
        text(copy.name),
        name_input,
        text(copy.language),
        languages,
        button(copy.save).on_press_maybe(state.can_save().then_some(Message::Save)),
    ]
    .spacing(12);
    if let Some(notice) = &state.notice {
        form = form.push(text(notice));
    }
    match state.status {
        Status::Saved => form = form.push(text(copy.saved)),
        Status::SaveFailed => form = form.push(text(copy.save_failed)),
        _ => {}
    }
    container(form).padding(24).into()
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
    fn save_uses_one_snapshot_and_close_waits_for_a_successful_write() {
        let mut model = model();
        let window = window::Id::unique();
        transition(&mut model, Message::LanguageSelected(Language::English));
        assert!(matches!(
            transition(&mut model, Message::Save),
            Some(Effect::Save(Preferences {
                language: Language::English,
                ..
            }))
        ));
        assert!(transition(&mut model, Message::NameChanged("Other".into())).is_none());
        assert!(transition(&mut model, Message::Save).is_none());
        assert!(transition(&mut model, Message::CloseRequested(window)).is_none());
        assert!(matches!(
            transition(&mut model, Message::Saved(true)),
            Some(Effect::Close(id)) if id == window
        ));
        assert_eq!(model.saved.name, "Campfire");
    }

    #[test]
    fn failing_to_save_retains_the_draft_for_retry() {
        let mut model = model();
        transition(&mut model, Message::NameChanged("Костёр".into()));
        transition(&mut model, Message::Save);
        transition(&mut model, Message::CloseRequested(window::Id::unique()));
        assert!(transition(&mut model, Message::Saved(false)).is_none());
        assert!(model.can_save());
        assert!(matches!(
            transition(&mut model, Message::Save),
            Some(Effect::Save(draft)) if draft.name == "Костёр"
        ));
    }
}
