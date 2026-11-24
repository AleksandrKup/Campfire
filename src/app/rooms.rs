use super::{Action, Campfire, RoomEntry, SavedRoom};
use crate::networking::room::{self, Invite, Member, Presence, RoomHandle};
use crate::ui::controls;
use crate::ui::theme::{self, accent_color, danger_color, muted_text_color};
use eframe::egui::{self, Color32, RichText};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

pub(super) struct RoomSession {
    pub(super) local_udp_address: Option<std::net::SocketAddrV4>,
    pub(super) router_mapping_status: Option<room::PortMappingStatus>,
    pub(super) admission_delegations: Vec<room::AdmissionDelegation>,
    pub(super) delegation_key_input: String,
    pub(super) shared_pins: Vec<room::SharedPin>,
    pub(super) access_decisions: Vec<room::AccessDecision>,
    pub(super) access_key_input: String,
    pub(super) private_call: bool,
    pub(super) pending_private_friends: Vec<String>,
    pub(super) private_idle_since: Option<Instant>,
    pub(super) invitation_lifetime: room::InvitationLifetime,
    pub(super) admission_requests: Vec<(String, Member)>,
    pub(super) handle: Option<RoomHandle>,
    pub(super) members: Vec<Member>,
    pub(super) avatars: super::profile_avatar::AvatarCache,
    pub(super) published_avatar: Option<crate::profile_avatar::AvatarDigest>,
    pub(super) connection_status:
        HashMap<String, crate::networking::connection_status::ConnectionStatus>,
    pub(super) own_id: String,
    pub(super) id: Option<String>,
    pub(super) connecting_id: Option<String>,
    pub(super) name: String,
    pub(super) pending_name: Option<String>,
    pub(super) invite_output: String,
    pub(super) last_presence: Presence,
    pub(super) pending_unwatches: HashSet<String>,
    pub(super) presence_tick: Instant,
    pub(super) media_sample_tick: Instant,
    pub(super) media_sample_received: HashMap<iroh::EndpointId, (u64, Instant)>,
    pub(super) viewer_drop_totals: HashMap<iroh::EndpointId, room::ViewerStreamDrops>,
}

impl RoomSession {
    pub(super) fn new() -> Self {
        Self {
            local_udp_address: None,
            router_mapping_status: None,
            admission_delegations: Vec::new(),
            delegation_key_input: String::new(),
            shared_pins: Vec::new(),
            access_decisions: Vec::new(),
            access_key_input: String::new(),
            private_call: false,
            pending_private_friends: Vec::new(),
            private_idle_since: None,
            invitation_lifetime: room::InvitationLifetime::default(),
            admission_requests: vec![],
            handle: None,
            members: vec![],
            avatars: Default::default(),
            published_avatar: None,
            connection_status: HashMap::new(),
            own_id: String::new(),
            id: None,
            connecting_id: None,
            name: String::new(),
            pending_name: None,
            invite_output: String::new(),
            last_presence: Presence::default(),
            pending_unwatches: HashSet::new(),
            presence_tick: Instant::now(),
            media_sample_tick: Instant::now(),
            media_sample_received: HashMap::new(),
            viewer_drop_totals: HashMap::new(),
        }
    }

    fn disconnect(&mut self) {
        self.local_udp_address = None;
        self.router_mapping_status = None;
        self.admission_delegations.clear();
        self.delegation_key_input.clear();
        self.shared_pins.clear();
        self.access_decisions.clear();
        self.access_key_input.clear();
        self.private_call = false;
        self.pending_private_friends.clear();
        self.private_idle_since = None;
        self.admission_requests.clear();
        self.handle.take();
        self.members.clear();
        self.avatars = Default::default();
        self.published_avatar = None;
        self.connection_status.clear();
        self.id = None;
        self.connecting_id = None;
        self.name.clear();
        self.invite_output.clear();
        self.last_presence = Presence::default();
        self.media_sample_received.clear();
        self.viewer_drop_totals.clear();
        self.pending_unwatches.clear();
    }
}

impl Campfire {
    pub(super) fn resume_pending_room(&mut self) {
        let Some(room_id) = &self.settings.pending_room_admission else {
            return;
        };
        if let Some(invite) = self
            .settings
            .rooms
            .iter()
            .find(|room| &room.id == room_id)
            .and_then(|room| Invite::parse(&room.invite).ok())
            .filter(|invite| invite.validity.automatic_admission && !invite.is_expired())
        {
            self.connect(Some(invite), None);
        } else {
            self.cancel_pending_room();
        }
    }

    pub(super) fn cancel_pending_room(&mut self) {
        if self.settings.pending_room_admission.take().is_some() {
            self.save_settings();
        }
    }

    pub(super) fn remember_invitation(&mut self, invite: &Invite) -> anyhow::Result<()> {
        let code = invite.encode()?;
        self.room.invite_output = code.clone();
        if invite.private_call_members.is_some() {
            return Ok(());
        }
        self.settings.last_invite = code.clone();
        let room = SavedRoom {
            name: self.room.name.clone(),
            invite: code,
            id: invite.room_id(),
        };
        if let Some(saved) = self
            .settings
            .rooms
            .iter_mut()
            .find(|saved| saved.id == room.id)
        {
            *saved = room;
        } else {
            self.settings.rooms.push(room);
        }
        Ok(())
    }
    pub(super) fn draw_admission_request(&mut self, context: &egui::Context) {
        let Some((request_id, member)) = self.room.admission_requests.first() else {
            return;
        };
        let request_id = request_id.clone();
        let decision =
            crate::ui::dialog::modal(egui::Id::new("room_admission")).show(context, |interface| {
                interface.set_width(430.0);
                interface.heading("Запрос на вход в комнату");
                interface.label(format!("{} хочет присоединиться", member.name));
                interface.add_space(8.0);
                interface.label("Ключ участника");
                interface.add(
                    egui::Label::new(
                        egui::RichText::new(member.address.id.to_string()).monospace(),
                    )
                    .wrap(),
                );
                interface.label(
                    "Имя можно изменить. Разрешение сохраняется для этого ключа и этой комнаты.",
                );
                interface.label("Запрос ожидает ответа до двух минут.");
                interface.add_space(12.0);
                interface
                    .horizontal(|interface| {
                        if interface
                            .add(controls::primary_button("Разрешить вход"))
                            .clicked()
                        {
                            Some(true)
                        } else if interface.button("Отклонить").clicked() {
                            Some(false)
                        } else {
                            None
                        }
                    })
                    .inner
            });
        let decision = decision
            .inner
            .or_else(|| decision.should_close().then_some(false));
        if let Some(allow) = decision {
            let queued = self.room.handle.as_ref().is_some_and(|handle| {
                handle
                    .commands
                    .try_send(room::Command::AdmissionDecision {
                        id: request_id.clone(),
                        allow,
                    })
                    .is_ok()
            });
            if queued {
                self.room
                    .admission_requests
                    .retain(|(id, _)| id != &request_id);
            } else {
                self.status = "Не удалось передать решение. Попробуйте ещё раз".into();
            }
        }
    }
    pub(super) fn connect(&mut self, invite: Option<Invite>, name: Option<String>) {
        self.leave_room();
        self.settings.pending_room_admission = invite
            .as_ref()
            .filter(|invite| invite.validity.automatic_admission && !invite.is_expired())
            .map(Invite::room_id);
        if let Some(invite) = &invite
            && self.settings.pending_room_admission.is_some()
        {
            self.room.name = invite.name.clone();
            if let Err(error) = self.remember_invitation(invite) {
                self.status = error.to_string();
                return;
            }
        }
        self.room.private_call = invite
            .as_ref()
            .is_some_and(|invite| invite.private_call_members.is_some());
        if self.room.private_call {
            self.room.private_idle_since = Some(Instant::now());
        }
        self.room.pending_name = name;
        self.chat.clear_history();
        self.save_settings();
        let room_id = invite.as_ref().map(Invite::room_id);
        self.room.connecting_id = room_id.clone();
        self.room.handle = Some(room::start_shared(
            self.paths.settings.clone(),
            self.settings.room_display_name(room_id.as_deref()),
            invite,
            self.active_network_mode,
            None,
            self.contacts
                .shared_endpoint
                .clone()
                .expect("App contacts own the shared UDP endpoint"),
            self.history_storage.clone(),
        ));
        self.status = "Подключение к комнате…".into();
        self.room_dialog = false;
        self.friends_page = false;
    }

    pub(super) fn remove_saved_room(&mut self, room_id: &str) {
        if !self.settings.rooms.iter().any(|room| room.id == room_id) {
            return;
        }
        if self.room.id.as_deref() == Some(room_id)
            || self.room.connecting_id.as_deref() == Some(room_id)
        {
            self.leave_room();
        }
        self.settings.rooms.retain(|room| room.id != room_id);
        self.settings.favorite_rooms.remove(room_id);
        if Invite::parse(&self.settings.last_invite).is_ok_and(|invite| invite.room_id() == room_id)
        {
            self.settings.last_invite.clear();
        }
        if self.settings.pending_room_admission.as_deref() == Some(room_id) {
            self.settings.pending_room_admission = None;
        }
        self.save_settings();
        self.status = "Комната убрана из списка".into();
    }

    pub(super) fn leave_room(&mut self) {
        self.message_changes.close_dialogs();
        self.request_deliveries.clear();
        self.friend_request = None;
        self.remember_draft();
        self.chat.close_room();
        self.profile_card = None;
        self.end_call();
        self.room.disconnect();
        self.missed_calls_dialog = false;
    }

    pub(super) fn draw_room_entry(&mut self, context: &egui::Context) {
        let modal = crate::ui::dialog::modal(egui::Id::new("room_entry"))
            .backdrop_color(Color32::from_black_alpha(156))
            .frame(crate::ui::dialog::frame(20))
            .show(context, |interface| {
                interface.set_width(424.0);
                interface.spacing_mut().item_spacing.y = 12.0;
                interface.label(RichText::new("Добавить комнату").strong().size(24.0));
                egui::Frame::new()
                    .fill(theme::control_surface_color())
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
                                        accent_color()
                                    } else {
                                        muted_text_color()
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
                        interface.label("По действующему приглашению участники входят автоматически.");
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
                        interface.label("Если участники недоступны, Campfire сохранит комнату и продолжит попытки подключения.");
                        if Invite::parse(&self.invite_input).is_ok_and(|invite| invite.is_expired()) {
                            interface.colored_label(danger_color(), "Приглашение истекло. Вернуться смогут только ранее одобренные участники.");
                        }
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
                        danger_color(),
                        "Приглашение не распознано. Скопируйте новое приглашение campfire:… целиком.",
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
                                .add_enabled(enabled, controls::primary_button(primary))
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
