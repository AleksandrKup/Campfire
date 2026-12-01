use super::super::appearance;
use campfire_application::profile::backup::{
    Error, Event, Passphrase, Preview, Request, Workspace,
};
use iced::{
    Element, Length,
    widget::{button, column, row, rule, text, text_input},
};

#[derive(Clone, Copy)]
pub struct BackupCopy {
    pub title: &'static str,
    pub export_description: &'static str,
    pub export_password: &'static str,
    pub minimum_password: &'static str,
    pub repeat_password: &'static str,
    pub passwords_mismatch: &'static str,
    pub create: &'static str,
    pub encrypting: &'static str,
    pub exported: &'static str,
    pub reveal: &'static str,
    pub restore_title: &'static str,
    pub restore_description: &'static str,
    pub choose: &'static str,
    pub restore_password: &'static str,
    pub enter_password: &'static str,
    pub verify: &'static str,
    pub verifying: &'static str,
    pub unnamed: &'static str,
    pub profile: fn(&str) -> String,
    pub room_identity: &'static str,
    pub contact_identity: &'static str,
    pub confirm_description: &'static str,
    pub confirm: &'static str,
    pub cancel: &'static str,
    pub staging: &'static str,
    pub export_failed: &'static str,
    pub inspect_failed: &'static str,
    pub stage_failed: &'static str,
    pub file_failed: &'static str,
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    #[cfg(windows)]
    KeyProtection(Option<bool>),
    ExportPassword(Passphrase),
    RepeatPassword(Passphrase),
    RestorePassword(Passphrase),
    Export,
    Reveal,
    Pick,
    Verify,
    ConfirmRestore,
    CancelRestore,
}

pub(super) struct Panel {
    copy: BackupCopy,
    #[cfg(windows)]
    protection: Option<bool>,
    export_password: Passphrase,
    confirmation: Passphrase,
    restore_password: Passphrase,
    selected: Option<String>,
    preview: Option<Preview>,
    exported: bool,
    pending: Option<Pending>,
    error: Option<Error>,
    restore_scheduled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    #[cfg(windows)]
    KeyProtection,
    Export,
    FileAction,
    Inspect,
    Restore,
}

impl Panel {
    pub(super) fn new(copy: BackupCopy) -> Self {
        Self {
            copy,
            #[cfg(windows)]
            protection: None,
            export_password: Passphrase::default(),
            confirmation: Passphrase::default(),
            restore_password: Passphrase::default(),
            selected: None,
            preview: None,
            exported: false,
            pending: None,
            error: None,
            restore_scheduled: false,
        }
    }

    #[cfg(windows)]
    pub(super) fn open(&mut self, workspace: &mut impl Workspace) {
        if self.protection.is_none() && !matches!(self.error, Some(Error::KeyProtection)) {
            self.update(workspace, Message::KeyProtection(None));
        }
    }

    pub(super) fn set_copy(&mut self, copy: BackupCopy) {
        self.copy = copy;
    }

    pub(super) fn close(&mut self, workspace: &mut impl Workspace) {
        self.export_password = Passphrase::default();
        self.confirmation = Passphrase::default();
        self.clear_restore(workspace);
    }

    pub(super) fn is_writing(&self) -> bool {
        match self.pending {
            #[cfg(windows)]
            Some(Pending::KeyProtection) => true,
            Some(Pending::Export | Pending::Restore) => true,
            _ => false,
        }
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn is_scheduled(&self) -> bool {
        self.restore_scheduled
    }

    pub(super) fn is_restoring(&self) -> bool {
        self.restore_scheduled || self.pending == Some(Pending::Restore)
    }

    pub(super) fn report_restore_failed(&mut self) {
        self.error = Some(Error::Restore);
    }

    /// Returns true only when a restore journal has been committed.
    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) -> bool {
        let Some(result) = workspace.poll_backup() else {
            return false;
        };
        self.pending = None;
        match result {
            #[cfg(windows)]
            Ok(Event::KeyProtection(enabled)) => self.protection = Some(enabled),
            #[cfg(windows)]
            Err(Error::KeyProtection) => {
                self.protection = None;
                self.error = Some(Error::KeyProtection);
            }
            Ok(Event::Exported) => self.exported = true,
            Ok(Event::Revealed | Event::PreviewCleared) => {}
            Ok(Event::Picked(name)) => self.selected = name,
            Ok(Event::Inspected(preview)) => self.preview = Some(preview),
            Ok(Event::RestoreScheduled) => {
                self.close(workspace);
                self.restore_scheduled = true;
                return true;
            }
            Err(error) => self.error = Some(error),
        }
        false
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        if self.pending.is_some() || self.restore_scheduled {
            return;
        }
        match message {
            #[cfg(windows)]
            Message::KeyProtection(requested) => {
                self.start(
                    workspace,
                    Request::KeyProtection(requested),
                    Pending::KeyProtection,
                    Error::KeyProtection,
                );
            }
            Message::ExportPassword(value) => self.export_password = value,
            Message::RepeatPassword(value) => self.confirmation = value,
            Message::RestorePassword(value) => self.restore_password = value,
            Message::Export if self.can_export() => {
                if self.start(
                    workspace,
                    Request::Export(self.export_password.clone()),
                    Pending::Export,
                    Error::Export,
                ) {
                    self.export_password = Passphrase::default();
                    self.confirmation = Passphrase::default();
                }
            }
            Message::Reveal if self.exported => {
                self.start(
                    workspace,
                    Request::RevealExport,
                    Pending::FileAction,
                    Error::FileAction,
                );
            }
            Message::Pick if self.preview.is_none() => {
                if self.start(
                    workspace,
                    Request::Pick,
                    Pending::FileAction,
                    Error::FileAction,
                ) {
                    self.selected = None;
                    self.restore_password = Passphrase::default();
                }
            }
            Message::Verify
                if self.selected.is_some() && self.restore_password.supports_inspection() =>
            {
                if self.start(
                    workspace,
                    Request::Inspect(self.restore_password.clone()),
                    Pending::Inspect,
                    Error::Inspect,
                ) {
                    self.restore_password = Passphrase::default();
                }
            }
            Message::ConfirmRestore => {
                if let Some(preview) = &self.preview {
                    self.start(
                        workspace,
                        Request::Restore(preview.ticket),
                        Pending::Restore,
                        Error::Restore,
                    );
                }
            }
            Message::CancelRestore => self.clear_restore(workspace),
            _ => {}
        }
    }

    fn can_export(&self) -> bool {
        self.export_password.supports_export()
            && self.export_password.as_str() == self.confirmation.as_str()
    }

    fn start(
        &mut self,
        workspace: &mut impl Workspace,
        request: Request,
        pending: Pending,
        error: Error,
    ) -> bool {
        self.error = None;
        if workspace.request_backup(request).is_ok() {
            self.pending = Some(pending);
            true
        } else {
            self.error = Some(error);
            false
        }
    }

    fn clear_restore(&mut self, workspace: &mut impl Workspace) {
        self.restore_password = Passphrase::default();
        self.selected = None;
        self.preview = None;
        self.error = None;
        workspace.clear_backup_preview();
    }

    pub(super) fn view(&self) -> Element<'_, Message> {
        let copy = self.copy;
        let enabled = self.pending.is_none() && !self.restore_scheduled;
        use crate::localization::tr;

        let mut protection = column![text(tr!(key_protection)).size(17)].spacing(8);
        #[cfg(windows)]
        {
            protection = protection.push(
                text(tr!(key_protection_windows_description))
                    .size(13)
                    .color(appearance::MUTED),
            );
            let (label, requested) = match self.protection {
                Some(true) => (tr!(disable_key_protection), Some(false)),
                Some(false) => (tr!(enable_key_protection), Some(true)),
                None => (tr!(refresh), None),
            };
            protection = protection.push(
                button(label)
                    .style(appearance::quiet)
                    .on_press_maybe(enabled.then_some(Message::KeyProtection(requested))),
            );
            if self.pending == Some(Pending::KeyProtection) {
                protection = protection.push(text(tr!(checking_key_protection)));
            }
        }
        #[cfg(not(windows))]
        {
            protection = protection.push(
                text(tr!(key_protection_linux_description))
                    .size(13)
                    .color(appearance::MUTED),
            );
        }

        let mut controls = column![
            text(copy.title).size(21),
            text(copy.export_description)
                .size(13)
                .color(appearance::MUTED),
            text(copy.export_password),
            password_field(
                &self.export_password,
                copy.minimum_password,
                Message::ExportPassword,
                enabled
            ),
            text(copy.repeat_password),
            password_field(&self.confirmation, "", Message::RepeatPassword, enabled)
                .on_submit_maybe((enabled && self.can_export()).then_some(Message::Export)),
        ]
        .spacing(9);
        if !self.confirmation.as_str().is_empty()
            && self.confirmation.as_str() != self.export_password.as_str()
        {
            controls = controls.push(text(copy.passwords_mismatch));
        }
        controls = controls.push(
            button(if self.pending == Some(Pending::Export) {
                copy.encrypting
            } else {
                copy.create
            })
            .style(appearance::accent)
            .on_press_maybe((enabled && self.can_export()).then_some(Message::Export)),
        );
        if self.exported {
            controls = controls.push(text(copy.exported)).push(
                button(copy.reveal)
                    .style(appearance::quiet)
                    .on_press_maybe(enabled.then_some(Message::Reveal)),
            );
        }
        controls = controls
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(text(copy.restore_title).size(17))
            .push(
                text(copy.restore_description)
                    .size(13)
                    .color(appearance::MUTED),
            );
        if let Some(preview) = &self.preview {
            let name = if preview.name.is_empty() {
                copy.unnamed
            } else {
                &preview.name
            };
            controls = controls.extend([
                text((copy.profile)(name)).into(),
                text(copy.room_identity).into(),
                text(&preview.room_identity)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .into(),
                text(copy.contact_identity).into(),
                text(&preview.contact_identity)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .into(),
                text(copy.confirm_description).into(),
                row![
                    button(copy.cancel)
                        .style(appearance::quiet)
                        .on_press_maybe(enabled.then_some(Message::CancelRestore)),
                    button(if self.pending == Some(Pending::Restore) {
                        copy.staging
                    } else {
                        copy.confirm
                    })
                    .style(appearance::danger_button)
                    .on_press_maybe(enabled.then_some(Message::ConfirmRestore)),
                ]
                .spacing(8)
                .width(Length::Fill)
                .wrap()
                .align_x(iced::Alignment::End)
                .into(),
            ]);
        } else {
            controls = controls.push(
                button(copy.choose)
                    .style(appearance::quiet)
                    .on_press_maybe(enabled.then_some(Message::Pick)),
            );
            if let Some(filename) = &self.selected {
                controls = controls
                    .push(text(filename).wrapping(text::Wrapping::WordOrGlyph))
                    .push(text(copy.restore_password))
                    .push(
                        password_field(
                            &self.restore_password,
                            copy.enter_password,
                            Message::RestorePassword,
                            enabled,
                        )
                        .on_submit_maybe(
                            (enabled && self.restore_password.supports_inspection())
                                .then_some(Message::Verify),
                        ),
                    )
                    .push(
                        button(if self.pending == Some(Pending::Inspect) {
                            copy.verifying
                        } else {
                            copy.verify
                        })
                        .style(appearance::accent)
                        .on_press_maybe(
                            (enabled && self.restore_password.supports_inspection())
                                .then_some(Message::Verify),
                        ),
                    );
            }
        }
        if self.restore_scheduled {
            controls = controls.push(text(copy.confirm_description));
        }
        controls = controls
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(protection);
        if let Some(error) = self.error {
            let message = match error {
                Error::Export => copy.export_failed,
                Error::Inspect => copy.inspect_failed,
                Error::Restore => copy.stage_failed,
                Error::FileAction => copy.file_failed,
                #[cfg(windows)]
                Error::KeyProtection => tr!(key_protection_failed),
            };
            controls = controls.push(text(message));
        }
        controls.max_width(620).width(Length::Fill).into()
    }
}

fn password_field<'a>(
    passphrase: &'a Passphrase,
    placeholder: &'static str,
    changed: fn(Passphrase) -> Message,
    enabled: bool,
) -> iced::widget::TextInput<'a, Message> {
    text_input(placeholder, passphrase.as_str())
        .style(appearance::fields::text_input)
        .secure(true)
        .on_input_maybe(enabled.then_some(move |value| changed(Passphrase::from_input(value))))
        .width(Length::Fill)
}
