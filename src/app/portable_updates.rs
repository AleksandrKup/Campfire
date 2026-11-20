use super::Campfire;
use crate::{portable_update, ui::settings as settings_ui};
use eframe::egui;

impl Campfire {
    pub(super) fn draw_portable_updates(&mut self, interface: &mut egui::Ui) {
        settings_ui::section(interface, "Обновления", |interface| {
            if portable_update::publisher_is_pinned(&self.paths.root) {
                interface
                    .label("Выберите подписанный манифест из папки рядом с новым Campfire.exe.");
                if interface.button("Выбрать обновление").clicked() {
                    let result = self.choose_portable_update();
                    show_error(result);
                }
            } else {
                interface
                    .label("Добавьте открытый ключ, полученный напрямую от издателя Campfire.");
                if interface.button("Добавить ключ издателя").clicked()
                    && let Some(key_file) = rfd::FileDialog::new()
                        .add_filter("Открытый ключ издателя", &["pub"])
                        .pick_file()
                {
                    let result = portable_update::pin_publisher(&self.paths.root, &key_file);
                    if result.is_ok() {
                        self.status = "Ключ издателя сохранён".into();
                    }
                    show_error(result);
                }
            }
        });
    }

    fn choose_portable_update(&mut self) -> anyhow::Result<()> {
        let Some(manifest) = rfd::FileDialog::new()
            .add_filter("Манифест обновления Campfire", &["json"])
            .pick_file()
        else {
            return Ok(());
        };
        let release = portable_update::checked_release(&self.paths.root, &manifest)?;
        let response = rfd::MessageDialog::new()
            .set_title("Обновление Campfire")
            .set_description(format!(
                "Подпись выпуска №{} проверена. Campfire закроется для установки.",
                release.sequence
            ))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show();
        if response == rfd::MessageDialogResult::Ok {
            portable_update::launch_installer(&self.paths.root, &manifest, &release)?;
            self.exiting = true;
            self.context.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        Ok(())
    }
}

fn show_error(result: anyhow::Result<()>) {
    if let Err(error) = result {
        rfd::MessageDialog::new()
            .set_title("Обновление Campfire")
            .set_description(format!("{error:#}"))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
}
