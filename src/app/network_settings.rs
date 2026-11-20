use super::Campfire;
use crate::networking::mode::NetworkMode;
use crate::ui::settings;
use eframe::egui;

impl Campfire {
    pub(super) fn draw_network_settings(&mut self, interface: &mut egui::Ui) {
        settings::section(interface, "Подключение", |interface| {
            interface.label("Режим применяется после полного выхода из Campfire и повторного запуска, включая список друзей и звонки.");
            egui::ComboBox::from_id_salt("network_mode")
                .selected_text(self.settings.network_mode.label())
                .width(350.0)
                .show_ui(interface, |interface| {
                    for mode in [NetworkMode::Internet, NetworkMode::LocalNetwork] {
                        interface.selectable_value(
                            &mut self.settings.network_mode,
                            mode,
                            mode.label(),
                        );
                    }
                });
            if self.settings.network_mode == NetworkMode::LocalNetwork {
                interface.label("Без внешнего relay и службы поиска адресов. Оба ПК должны иметь доступные друг другу адреса в локальной сети или VPN. Приглашение должно содержать актуальный прямой адрес; входящие UDP-соединения должен разрешать брандмауэр.");
                interface.small("Режим не ограничивает адреса частными диапазонами: можно использовать прямой адрес своей VPN. Это не замена брандмауэру.");
            }
            if self.settings.network_mode != self.active_network_mode {
                interface.colored_label(
                    crate::ui::theme::accent_color(),
                    "Для смены режима полностью завершите Campfire через меню и запустите снова.",
                );
            }
            interface.small(format!("Сейчас: {}", self.active_network_mode.label()));
        });
    }
}
