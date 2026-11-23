use super::Campfire;
use crate::networking::vpn_bypass;
use crate::ui::settings;
use eframe::egui;

impl Campfire {
    pub(super) fn draw_network_settings(&mut self, interface: &mut egui::Ui) {
        settings::section(interface, "Подключение", |interface| {
            interface.label("Комнаты и список друзей используют прямое соединение QUIC. Для входа нужен доступный IP-адрес и UDP-порт участника.");
            interface.separator();
            let mut bypass_changed = interface
                .add_enabled(
                    cfg!(windows),
                    egui::Checkbox::new(&mut self.settings.bypass_vpn, "Обход VPN"),
                )
                .changed();
            if self.settings.bypass_vpn && cfg!(windows) {
                let selected_name = self.settings.vpn_adapter.as_ref().map_or(
                    "Выберите физический адаптер",
                    |adapter| adapter.name.as_str(),
                );
                egui::ComboBox::from_id_salt("vpn_physical_adapter")
                    .selected_text(selected_name)
                    .show_ui(interface, |interface| match vpn_bypass::adapters() {
                        Ok(adapters) if adapters.is_empty() => {
                            interface.small("Физические адаптеры Wi-Fi и Ethernet не найдены.");
                        }
                        Ok(adapters) => {
                            for adapter in adapters {
                                let selected = self
                                    .settings
                                    .vpn_adapter
                                    .as_ref()
                                    .is_some_and(|current| current.id == adapter.id);
                                if interface
                                    .selectable_label(selected, &adapter.name)
                                    .clicked()
                                {
                                    self.settings.vpn_adapter = Some(adapter);
                                    bypass_changed = true;
                                }
                            }
                        }
                        Err(error) => {
                            interface.small(error);
                        }
                    });
            }
            if bypass_changed {
                self.save_settings();
            }
            interface.small("Прямой QUIC использует выбранный физический адаптер Wi-Fi или Ethernet. Если маршрут недоступен, Campfire не переключается на VPN.");
            let selected_id = self
                .settings
                .vpn_adapter
                .as_ref()
                .map(|adapter| adapter.id.as_str());
            if self.settings.bypass_vpn != vpn_bypass::enabled()
                || (self.settings.bypass_vpn && selected_id != self.active_vpn_adapter.as_deref())
            {
                interface.colored_label(
                    crate::ui::theme::accent_color(),
                    "Изменение вступит в силу после полного перезапуска Campfire.",
                );
            }
            match crate::networking::vpn_bypass::active() {
                Ok(Some(adapter)) => {
                    interface.small(format!("Активный адаптер: {}", adapter.name));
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
#[ignore = "Opens an isolated Campfire window and validates the selected physical adapter"]
fn selected_physical_adapter_settings_start_real_campfire() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    struct VpnSettingsWindow {
        app: Campfire,
        deadline: Instant,
        result: Arc<Mutex<Option<iroh::EndpointAddr>>>,
    }

    impl eframe::App for VpnSettingsWindow {
        fn logic(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
            self.app.logic(context, frame);
        }

        fn ui(&mut self, interface: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.app.ui(interface, frame);
            let address = self.app.contact_address.clone();
            if address.is_some() || Instant::now() >= self.deadline {
                *self.result.lock().unwrap() = address;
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
    settings.value.bypass_vpn = true;
    settings.value.vpn_adapter = Some(vpn_bypass::connected_test_adapter()?);
    settings.value.close_to_tray = false;
    let preferences = crate::ui::window_preferences::WindowPreferences::load(&paths.settings)?;
    let result = Arc::new(Mutex::new(None));
    let result_in_window = Arc::clone(&result);
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(crate::configure_test_event_loop)),
        ..Default::default()
    };
    eframe::run_native(
        "Campfire — обход VPN",
        options,
        Box::new(move |creation| {
            let mut app = Campfire::new(creation, paths, settings, preferences);
            app.settings_dialog = true;
            app.settings_page = crate::ui::settings::SettingsPage::Application;
            Ok(Box::new(VpnSettingsWindow {
                app,
                deadline: Instant::now() + Duration::from_secs(20),
                result: result_in_window,
            }))
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))?;
    let adapter = crate::networking::vpn_bypass::active()
        .map_err(anyhow::Error::msg)?
        .context("VPN bypass setting was not activated on start")?;
    let address = result
        .lock()
        .unwrap()
        .clone()
        .context("No Campfire contact address received")?;
    ensure!(address.relay_urls().next().is_none());
    ensure!(
        address.ip_addrs().any(|socket| socket.ip() == adapter.ipv4),
        "Direct endpoint did not use {}",
        adapter.name
    );
    println!("Campfire direct QUIC uses {}", adapter.name);
    Ok(())
}
