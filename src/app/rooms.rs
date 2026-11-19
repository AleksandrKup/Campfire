use super::{Action, Campfire, RoomEntry};
use crate::network::{self, Invite, Presence};
use crate::ui_bits::{self as interface_components, ACCENT, MUTED, RED, SURFACE};
use eframe::egui::{self, Color32, RichText};

impl Campfire {
    pub(super) fn connect(&mut self, invite: Option<Invite>, name: Option<String>) {
        self.leave_room();
        self.pending_room_name = name;
        self.messages.clear();
        self.seen.clear();
        self.downloaded.clear();
        self.downloads.clear();
        self.file_verifications.clear();
        self.save_settings();
        self.handle = Some(network::start(
            self.paths.settings.clone(),
            self.settings.name.trim().to_owned(),
            invite,
            false,
        ));
        self.status = "Подключение к комнате…".into();
        self.room_dialog = false;
        self.friends_page = false;
    }

    pub(super) fn leave_room(&mut self) {
        self.chat_media.reset_room();
        self.chat_search.reset_room();
        self.profile_card = None;
        self.message_scroll_target = None;
        self.message_highlight = None;
        self.remember_draft();
        self.draft.clear();
        self.reply_to = None;
        self.end_call();
        self.handle.take();
        self.members.clear();
        self.connection_status.clear();
        self.room_id = None;
        self.room_name.clear();
        self.invite_output.clear();
        self.last_presence = Presence::default();
        self.missed_calls_dialog = false;
    }

    pub(super) fn draw_room_entry(&mut self, context: &egui::Context) {
        let modal = egui::Modal::new(egui::Id::new("room_entry"))
            .backdrop_color(Color32::from_black_alpha(156))
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .corner_radius(16)
                    .inner_margin(24),
            )
            .show(context, |interface| {
                interface.set_width(424.0);
                interface.spacing_mut().item_spacing.y = 12.0;
                interface.label(RichText::new("Добавить комнату").strong().size(24.0));
                egui::Frame::new()
                    .fill(interface_components::CONTROL_SURFACE)
                    .corner_radius(10)
                    .inner_margin(3)
                    .show(interface, |interface| {
                        interface.horizontal(|interface| {
                            for (entry, title) in [
                                (RoomEntry::Create, "Создать"),
                                (RoomEntry::Join, "По приглашению"),
                            ] {
                                let selected = self.room_entry == entry;
                                let button =
                                    egui::Button::new(RichText::new(title).color(if selected {
                                        ACCENT
                                    } else {
                                        MUTED
                                    }))
                                    .selected(selected)
                                    .corner_radius(7)
                                    .min_size(egui::vec2(116.0, 34.0));
                                if interface.add(button).clicked() {
                                    self.room_entry = entry;
                                    self.invalid_room_invite = false;
                                }
                            }
                        });
                    });
                let (field, primary, enabled) = match self.room_entry {
                    RoomEntry::Create => {
                        interface.label(RichText::new("Название комнаты").strong());
                        let field = interface.add(
                            egui::TextEdit::singleline(&mut self.new_room_name)
                                .char_limit(60)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(12, 10))
                                .hint_text("Например, Вечер у костра"),
                        );
                        (
                            field,
                            "Создать комнату",
                            !self.new_room_name.trim().is_empty(),
                        )
                    }
                    RoomEntry::Join => {
                        interface.label(RichText::new("Приглашение").strong());
                        let field = interface.add(
                            egui::TextEdit::multiline(&mut self.invite_input)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(12, 10))
                                .hint_text("Вставьте приглашение из Campfire"),
                        );
                        (
                            field,
                            "Войти в комнату",
                            !self.invite_input.trim().is_empty(),
                        )
                    }
                };
                if field.changed() {
                    self.invalid_room_invite = false;
                }
                if self.invalid_room_invite && self.room_entry == RoomEntry::Join {
                    interface.colored_label(
                        RED,
                        "Приглашение не распознано. Проверьте, что скопировали его целиком.",
                    );
                }
                let enter = self.room_entry == RoomEntry::Create
                    && field.lost_focus()
                    && interface.input(|input| input.key_pressed(egui::Key::Enter));
                interface
                    .with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |interface| {
                            let submit = interface
                                .add_enabled(enabled, interface_components::primary_button(primary))
                                .clicked();
                            if enabled && (submit || enter) {
                                match self.room_entry {
                                    RoomEntry::Create => self.actions.push(Action::Create),
                                    RoomEntry::Join
                                        if Invite::parse(&self.invite_input).is_ok() =>
                                    {
                                        self.actions.push(Action::Join);
                                    }
                                    RoomEntry::Join => self.invalid_room_invite = true,
                                }
                            }
                            interface.button("Отмена").clicked()
                        },
                    )
                    .inner
            });
        if modal.inner || modal.should_close() {
            self.room_dialog = false;
            self.invalid_room_invite = false;
        }
    }
}
