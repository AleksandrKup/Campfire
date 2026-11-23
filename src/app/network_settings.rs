use super::Campfire;
use crate::networking::vpn_bypass;
use crate::ui::settings;
use eframe::egui;
use std::net::SocketAddr;

fn parse_external_room_address(input: &str) -> Result<Option<SocketAddr>, &'static str> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    let address: SocketAddr = input.parse().map_err(
        |_| "Введите IP и UDP-порт в формате 203.0.113.10:50000 или [2001:db8::10]:50000.",
    )?;
    if address.port() == 0
        || address.ip().is_unspecified()
        || address.ip().is_loopback()
        || address.ip().is_multicast()
        || matches!(address.ip(), std::net::IpAddr::V4(ip) if ip.is_broadcast())
    {
        return Err("Укажите доступный другим участникам IP и ненулевой UDP-порт.");
    }
    Ok(Some(address))
}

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
        settings::section(
            interface,
            "Прямой вход из другой сети",
            |interface| {
                interface.label("Внешний IP и UDP-порт для приглашений");
                interface.horizontal_wrapped(|interface| {
                    if interface
                        .add(
                            egui::TextEdit::singleline(&mut self.external_room_address_input)
                                .hint_text("203.0.113.10:50000")
                                .desired_width(245.0),
                        )
                        .changed()
                    {
                        self.external_room_address_error = None;
                    }
                    if interface.button("Сохранить адрес").clicked() {
                        match parse_external_room_address(&self.external_room_address_input) {
                            Ok(address) => {
                                self.settings.external_room_address = address;
                                self.external_room_address_error = None;
                                self.save_settings();
                            }
                            Err(error) => self.external_room_address_error = Some(error),
                        }
                    }
                });
                if let Some(error) = self.external_room_address_error {
                    interface.colored_label(crate::ui::theme::danger_color(), error);
                }
                if let Some(port) = self.room.udp_port {
                    interface.small(format!("Локальный UDP-порт комнаты: {port}"));
                } else {
                    interface.small("Откройте комнату, чтобы увидеть её локальный UDP-порт.");
                }
                interface.small("Если ПК за роутером, направьте внешний UDP-порт на локальный порт комнаты. Сохранённый адрес попадёт в новые приглашения после повторного входа в комнату. Чтобы убрать адрес, сохраните пустое поле.");
            },
        );
    }
}

#[cfg(test)]
#[test]
fn external_room_address_requires_a_usable_ip_and_port() {
    assert_eq!(parse_external_room_address(" ").unwrap(), None);
    for valid in [" 203.0.113.10:50000 ", "[2001:db8::10]:50000"] {
        assert_eq!(
            parse_external_room_address(valid).unwrap(),
            valid.trim().parse().ok()
        );
    }
    for invalid in [
        "host.example:50000",
        "127.0.0.1:50000",
        "0.0.0.0:50000",
        "203.0.113.10:0",
        "224.0.0.1:50000",
    ] {
        assert!(parse_external_room_address(invalid).is_err());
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
