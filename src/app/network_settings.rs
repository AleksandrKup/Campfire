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
            interface.separator();
            interface.add_enabled(
                cfg!(windows),
                egui::Checkbox::new(
                    &mut self.settings.bypass_happ,
                    "Обходить Happ (Wi-Fi и Ethernet)",
                ),
            );
            interface.small("Campfire направляет прямые соединения QUIC и relay через активный физический адаптер Wi-Fi или Ethernet. Если маршрут недоступен, соединение через VPN не используется.");
            if self.settings.bypass_happ != crate::networking::happ_bypass::enabled() {
                interface.colored_label(
                    crate::ui::theme::accent_color(),
                    "Изменение вступит в силу после полного перезапуска Campfire.",
                );
            }
            match crate::networking::happ_bypass::active() {
                Ok(Some(adapter)) => {
                    interface.small(format!("Активный адаптер: {}", adapter.name));
                    if self.active_network_mode == NetworkMode::LocalNetwork {
                        interface.small("Relay отключён в режиме локальной сети.");
                    } else if let Some(status) = self.wifi_transport_status {
                        match status.public_quic {
                            Some(true) => {
                                interface.small(
                                    "Прямой QUIC: внешний UDP отвечает через выбранный адаптер.",
                                );
                            }
                            Some(false) => {
                                interface.colored_label(
                                    crate::ui::theme::accent_color(),
                                    "Прямой QUIC: внешний UDP не ответил через выбранный адаптер.",
                                );
                            }
                            None => {
                                interface.small("Прямой QUIC: проверка внешнего UDP…");
                            }
                        }
                        if status.relay_connected {
                            interface.small("Relay подключён через выбранный адаптер.");
                        } else {
                            interface.colored_label(
                                crate::ui::theme::accent_color(),
                                crate::networking::happ_bypass::RELAY_ERROR,
                            );
                        }
                    }
                }
                Err(error) => {
                    interface.colored_label(crate::ui::theme::accent_color(), error);
                }
                Ok(None) => {}
            }
        });
    }
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "Opens an isolated Campfire window and connects to the public relay with Happ active"]
fn happ_physical_adapter_settings_start_real_campfire() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    struct WifiWindow {
        app: Campfire,
        deadline: Instant,
        result: Arc<Mutex<Option<crate::networking::happ_bypass::TransportStatus>>>,
    }

    impl eframe::App for WifiWindow {
        fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
            self.app.logic(context, frame);
        }

        fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.app.ui(interface, frame);
            let status = self.app.wifi_transport_status;
            if status.is_some_and(|status| status.relay_connected && status.public_quic.is_some())
                || Instant::now() >= self.deadline
            {
                *self.result.lock().unwrap() = status;
                interface
                    .ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                interface
                    .ctx()
                    .request_repaint_after(Duration::from_millis(100));
            }
        }

        fn on_exit(&mut self, graphics: Option<&eframe::glow::Context>) {
            self.app.on_exit(graphics);
        }
    }

    crate::validate_ui_fixture_directory()?;
    let paths = crate::storage::DataPaths::initialize()?;
    let mut settings = super::load_settings(&paths.settings)?;
    settings.value.bypass_happ = true;
    settings.value.close_to_tray = false;
    settings.value.network_mode = NetworkMode::Internet;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let result = Arc::new(Mutex::new(None));
    let result_in_window = Arc::clone(&result);
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire — обход Happ",
        options,
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            app.settings_dialog = true;
            app.settings_page = crate::ui::settings::SettingsPage::Application;
            Ok(Box::new(WifiWindow {
                app,
                deadline: Instant::now() + Duration::from_secs(20),
                result: result_in_window,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    let adapter = crate::networking::happ_bypass::active()
        .map_err(anyhow::Error::msg)?
        .context("Happ bypass setting was not activated on start")?;
    let status = result
        .lock()
        .unwrap()
        .context("No Campfire transport status received")?;
    ensure!(
        status.relay_connected,
        "Friends service did not reach the public relay via {}",
        adapter.name
    );
    println!(
        "Campfire via {}: public relay connected, external QUIC response: {:?}",
        adapter.name, status.public_quic
    );
    Ok(())
}
