use crate::ui::{controls, theme};
use age::secrecy::SecretString;
use eframe::egui;
use zeroize::{Zeroize, Zeroizing};

#[derive(Default)]
pub(crate) struct BackupForm {
    password: Zeroizing<String>,
    confirmation: Zeroizing<String>,
}

impl BackupForm {
    pub(crate) fn show(&mut self, interface: &mut egui::Ui, pending: bool) -> Option<SecretString> {
        interface
            .add_enabled_ui(!pending, |interface| {
                interface.label("Пароль резервной копии");
                password_field(interface, &mut self.password, "Не менее 12 символов");
                interface.label("Повторите пароль");
                password_field(interface, &mut self.confirmation, "");
                let passwords_match = self.password.as_str() == self.confirmation.as_str();
                if !self.confirmation.is_empty() && !passwords_match {
                    interface.colored_label(theme::danger_color(), "Пароли не совпадают");
                }
                let valid =
                    passwords_match && crate::profile_backup::valid_passphrase(&self.password);
                if interface
                    .add_enabled(valid, controls::primary_button("Создать копию"))
                    .clicked()
                {
                    self.confirmation.zeroize();
                    Some(SecretString::from(std::mem::take(&mut *self.password)))
                } else {
                    None
                }
            })
            .inner
    }

    pub(crate) fn clear(&mut self) {
        self.password.zeroize();
        self.confirmation.zeroize();
    }
}

pub(crate) fn password_field(interface: &mut egui::Ui, password: &mut String, hint: &str) {
    let mut field = egui::TextEdit::singleline(password)
        .password(true)
        .char_limit(128)
        .hint_text(hint)
        .show(interface);
    field.state.clear_undoer();
    field.state.store(interface.ctx(), field.response.id);
}
