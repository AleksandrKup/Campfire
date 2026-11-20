mod state;
pub(crate) use state::FriendRequests;
use state::RequestState;

use super::{Action, Campfire};
use crate::networking::{contacts::Friend, room::Command};
use eframe::egui;
use std::time::{Duration, Instant};

impl Campfire {
    pub(super) fn has_pending_friend(&self, peer: &str) -> bool {
        self.settings.friend_requests.0.iter().any(|request| {
            request.state == RequestState::Outgoing
                && self.room.id.as_deref() == Some(&request.room_id)
                && request.profile.room_peer == peer
        })
    }

    fn request_peer_available(&self, request: &state::FriendRequest) -> bool {
        self.room.id.as_deref() == Some(request.room_id.as_str())
            && self.room.members.iter().any(|member| {
                member.address.id.to_string() == request.profile.room_peer
                    && member
                        .contact
                        .as_ref()
                        .is_some_and(|address| address.id == request.profile.address.id)
            })
    }

    pub(super) fn start_friend_request(&mut self, peer: &str) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.settings.blocks_room_peer(peer),
            "Сначала разблокируйте контакт"
        );
        if self.has_pending_friend(peer) {
            return Ok(());
        }
        let member = self
            .room
            .members
            .iter()
            .find(|member| member.address.id.to_string() == peer)
            .ok_or_else(|| anyhow::anyhow!("Участник уже вышел"))?;
        let address = member
            .contact
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Контакт участника ещё не подключён"))?;
        anyhow::ensure!(
            !self
                .settings
                .friends
                .iter()
                .any(|friend| friend.address.id == address.id),
            "Этот ключ контакта уже сохранён. Изменившийся ключ комнаты требует отдельной проверки профиля"
        );
        anyhow::ensure!(
            !self
                .settings
                .blocked_contacts
                .contains_key(&address.id.to_string()),
            "Контакт заблокирован"
        );
        let room_id = self
            .room
            .id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Комната не подключена"))?;
        use base64::Engine;
        let token =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
        self.settings.friend_requests.record(
            &room_id,
            Friend {
                name: member.name.clone(),
                address,
                room_peer: peer.into(),
                token,
            },
            RequestState::Outgoing,
        );
        self.status = "Заявка сохранена и ожидает доставки".into();
        self.save_settings();
        Ok(())
    }

    pub(super) fn receive_friend_request(&mut self, peer: String, profile: Friend) {
        let Some(room_id) = self.room.id.clone() else {
            return;
        };
        if self
            .settings
            .friends
            .iter()
            .any(|friend| friend.address.id == profile.address.id)
        {
            // A room peer can announce a contact address without proving possession of its key.
            // Never disclose an established token to a different authenticated room identity.
            let Some(token) =
                state::established_retry_token(&self.settings.friends, profile.address.id, &peer)
            else {
                return;
            };
            // Retry an acceptance lost during shutdown, using the established shared token.
            if let Ok(own) = self.own_contact(token)
                && let Some(handle) = &self.room.handle
            {
                let _ = handle.commands.try_send(Command::FriendAccepted {
                    peer,
                    request_token: profile.token,
                    profile: own,
                });
            }
            return;
        }
        let blocked = self
            .settings
            .blocked_contacts
            .contains_key(&profile.address.id.to_string())
            || self.settings.blocks_room_peer(&peer);
        let (id, changed) =
            self.settings
                .friend_requests
                .record(&room_id, profile, RequestState::Incoming);
        if blocked {
            if let Some(request) = self
                .settings
                .friend_requests
                .0
                .iter_mut()
                .find(|request| request.id == id)
            {
                request.state = RequestState::Declined;
            }
        } else if changed
            && self.friend_request.is_none()
            && self
                .settings
                .friend_requests
                .get(&id)
                .is_some_and(|request| request.state == RequestState::Incoming)
        {
            self.friend_request = Some(id);
        }
        if changed {
            self.save_settings();
        }
    }

    pub(super) fn decide_friend_request(&mut self, accept: bool) -> anyhow::Result<()> {
        let request = self
            .friend_request
            .as_deref()
            .and_then(|id| self.settings.friend_requests.get(id))
            .cloned()
            .filter(|request| request.state == RequestState::Incoming)
            .ok_or_else(|| anyhow::anyhow!("Заявка уже обработана"))?;
        if accept {
            anyhow::ensure!(
                self.request_peer_available(&request) && self.contact_address.is_some(),
                "Для принятия заявки оба участника должны быть в исходной комнате"
            );
            anyhow::ensure!(
                !self
                    .settings
                    .blocked_contacts
                    .contains_key(&request.profile.address.id.to_string())
                    && !self.settings.blocks_room_peer(&request.profile.room_peer),
                "Контакт заблокирован"
            );
            let token = self.settings.friend_requests.accepted_token(&request);
            let own = self.own_contact(token.clone())?;
            self.settings
                .friend_requests
                .mark_accepted(&request.id, token.clone());
            let command = Command::FriendAccepted {
                peer: request.profile.room_peer.clone(),
                request_token: request.profile.token.clone(),
                profile: own,
            };
            let mut friend = request.profile;
            friend.token = token;
            self.store_friend(friend);
            if let Some(handle) = &self.room.handle {
                let _ = handle.commands.try_send(command);
            }
            self.status = "Друг добавлен".into();
        } else {
            if let Some(saved) = self
                .settings
                .friend_requests
                .0
                .iter_mut()
                .find(|saved| saved.id == request.id)
            {
                saved.state = RequestState::Declined;
            }
            self.request_deliveries.remove(&request.id);
            self.status = "Отказ сохранён; доставка при подключении к исходной комнате".into();
            self.save_settings();
        }
        self.friend_request = None;
        Ok(())
    }

    pub(super) fn cancel_friend_request(&mut self, id: &str) {
        if let Some(request) = self
            .settings
            .friend_requests
            .0
            .iter_mut()
            .find(|request| request.id == id && request.state == RequestState::Outgoing)
        {
            request.state = RequestState::Cancelled;
            self.request_deliveries.remove(id);
            self.status = "Отмена сохранена; доставка при подключении к исходной комнате".into();
            self.save_settings();
        }
    }

    pub(super) fn receive_friend_acceptance(
        &mut self,
        peer: &str,
        request_token: &str,
        profile: Friend,
    ) {
        let Some(room_id) = &self.room.id else { return };
        let matches = self
            .settings
            .friend_requests
            .matching(room_id, peer, request_token, RequestState::Outgoing)
            .is_some_and(|request| request.profile.address.id == profile.address.id);
        let identity = profile.address.id;
        let established_token = profile.token.clone();
        if matches
            && !self
                .settings
                .blocked_contacts
                .contains_key(&profile.address.id.to_string())
        {
            self.store_friend(profile);
            self.status = "Друг добавлен".into();
        }
        if self.settings.accepts_contact(&identity.to_string())
            && self
                .settings
                .friends
                .iter()
                .any(|friend| friend.address.id == identity && friend.token == established_token)
            && let Some(handle) = &self.room.handle
        {
            let _ = handle.commands.try_send(Command::FriendDecisionAck {
                peer: peer.into(),
                request_token: request_token.into(),
            });
        }
    }

    pub(super) fn receive_friend_decision(&mut self, peer: &str, token: &str, cancelled: bool) {
        let Some(room_id) = self.room.id.clone() else {
            return;
        };
        if cancelled {
            let revoke = self
                .settings
                .friend_requests
                .cancelled_establishment(&room_id, peer, token, &self.settings.friends)
                .map(|identity| identity.to_string());
            if let Some(identity) = revoke {
                self.remove_contact(&identity, false);
            }
        }
        let states: &[RequestState] = if cancelled {
            &[
                RequestState::Incoming,
                RequestState::Declined,
                RequestState::Accepted,
            ]
        } else {
            &[RequestState::Outgoing]
        };
        let changed = self
            .settings
            .friend_requests
            .remove_matching(&room_id, peer, token, states);
        if let Some(handle) = &self.room.handle {
            let _ = handle.commands.try_send(Command::FriendDecisionAck {
                peer: peer.into(),
                request_token: token.into(),
            });
        }
        if changed {
            self.save_settings();
        }
    }

    pub(super) fn receive_friend_decision_ack(&mut self, peer: &str, token: &str) {
        if let Some(room_id) = &self.room.id
            && self.settings.friend_requests.remove_matching(
                room_id,
                peer,
                token,
                &[
                    RequestState::Declined,
                    RequestState::Cancelled,
                    RequestState::Accepted,
                ],
            )
        {
            self.save_settings();
        }
    }

    pub(super) fn poll_friend_requests(&mut self) {
        if self
            .friend_request
            .as_deref()
            .is_some_and(|id| self.settings.friend_requests.get(id).is_none())
        {
            self.friend_request = None;
        }
        self.request_deliveries
            .retain(|id, _| self.settings.friend_requests.get(id).is_some());
        if self.contact_address.is_none() {
            return;
        }
        let requests = self.settings.friend_requests.0.clone();
        for request in requests {
            if !self.request_peer_available(&request) {
                self.request_deliveries.remove(&request.id);
                continue;
            }
            if request.state == RequestState::Incoming
                || self
                    .request_deliveries
                    .get(&request.id)
                    .is_some_and(|sent| sent.elapsed() < Duration::from_secs(5))
            {
                continue;
            }
            let peer = request.profile.room_peer.clone();
            let request_token = request.profile.token.clone();
            let command = match request.state {
                RequestState::Outgoing => {
                    let Ok(profile) = self.own_contact(request_token) else {
                        continue;
                    };
                    Command::FriendRequest { peer, profile }
                }
                RequestState::Declined => Command::FriendDeclined {
                    peer,
                    request_token,
                },
                RequestState::Cancelled => Command::FriendCancelled {
                    peer,
                    request_token,
                },
                RequestState::Accepted => {
                    let Some(friend) = self.settings.friends.iter().find(|friend| {
                        friend.address.id == request.profile.address.id
                            && Some(&friend.token) == request.established_token.as_ref()
                    }) else {
                        continue;
                    };
                    let Ok(profile) = self.own_contact(friend.token.clone()) else {
                        continue;
                    };
                    Command::FriendAccepted {
                        peer,
                        request_token,
                        profile,
                    }
                }
                RequestState::Incoming => continue,
            };
            if self
                .room
                .handle
                .as_ref()
                .is_some_and(|handle| handle.commands.try_send(command).is_ok())
            {
                self.request_deliveries.insert(request.id, Instant::now());
            }
        }
    }

    pub(super) fn draw_friend_requests(&mut self, interface: &mut egui::Ui) {
        let requests: Vec<_> = self
            .settings
            .friend_requests
            .0
            .iter()
            .filter(|request| {
                matches!(
                    request.state,
                    RequestState::Incoming | RequestState::Outgoing
                )
            })
            .cloned()
            .collect();
        if requests.is_empty() {
            return;
        }
        interface.collapsing(format!("Заявки · {}", requests.len()), |interface| {
            egui::ScrollArea::vertical()
                .id_salt("saved_friend_requests")
                .max_height(220.0)
                .show(interface, |interface| {
                    for request in requests {
                        let room = self
                            .settings
                            .rooms
                            .iter()
                            .find(|room| room.id == request.room_id)
                            .map_or("Сохранённая комната", |room| {
                                room.name.as_str()
                            })
                            .to_owned();
                        interface.horizontal_wrapped(|interface| {
                            interface
                                .label(format!(
                                    "{} · {} · {room}",
                                    if request.state == RequestState::Incoming {
                                        "Входящая"
                                    } else {
                                        "Исходящая"
                                    },
                                    request.profile.name
                                ))
                                .on_hover_text(request.profile.address.id.to_string());
                            if request.state == RequestState::Incoming {
                                if interface.button("Посмотреть").clicked() {
                                    self.actions
                                        .push(Action::ShowFriendRequest(request.id.clone()));
                                }
                            } else if interface.button("Отменить заявку").clicked() {
                                self.actions
                                    .push(Action::CancelFriendRequest(request.id.clone()));
                            }
                            if !self.request_peer_available(&request) {
                                interface.small("Ожидает входа участников в исходную комнату");
                                if self.room.id.as_deref() != Some(request.room_id.as_str())
                                    && let Some(index) = self
                                        .settings
                                        .rooms
                                        .iter()
                                        .position(|room| room.id == request.room_id)
                                    && interface.button("Открыть комнату").clicked()
                                {
                                    self.actions.push(Action::SelectRoom(index));
                                }
                            }
                        });
                        interface.separator();
                    }
                });
        });
    }

    pub(super) fn draw_friend_request_dialog(&mut self, context: &egui::Context) {
        if self.call.incoming_call.is_some() {
            return;
        }
        let request = self
            .friend_request
            .as_deref()
            .and_then(|id| self.settings.friend_requests.get(id))
            .cloned()
            .filter(|request| request.state == RequestState::Incoming);
        let Some(request) = request else {
            self.friend_request = None;
            return;
        };
        let available = self.request_peer_available(&request) && self.contact_address.is_some();
        let dialog = crate::ui::dialog::modal(egui::Id::new("saved_friend_request")).show(context, |interface| {
                interface.set_width(420.0);
                interface.heading("Заявка в друзья");
                interface.label(format!("{} хочет добавить тебя в друзья", request.profile.name));
                interface.small("Ключ участника комнаты");
                interface.add(egui::Label::new(egui::RichText::new(&request.profile.room_peer).monospace()).wrap());
                interface.small("Ключ контакта");
                interface.add(egui::Label::new(egui::RichText::new(request.profile.address.id.to_string()).monospace()).wrap());
                if !available { interface.label("Заявка сохранена. Для принятия оба участника должны войти в исходную комнату. Отклонить можно сейчас."); }
                interface.horizontal(|interface| {
                    if interface.add_enabled(available, egui::Button::new("Принять")).clicked() { self.actions.push(Action::AcceptFriend); }
                    if interface.button("Отклонить").clicked() { self.actions.push(Action::DeclineFriend); }
                    if interface.button("Позже").clicked() { self.friend_request = None; }
                });
            });
        if dialog.should_close() {
            self.friend_request = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Explicit synthetic saved friend requests; no room, microphone or real contacts"]
    fn friend_requests_ui_fixture() -> anyhow::Result<()> {
        crate::validate_ui_fixture_directory()?;
        let paths = crate::storage::DataPaths::initialize()?;
        let profile_path = paths.settings.join("settings.json");
        let mut settings = super::super::load_settings(&paths.settings)?.value;
        if settings.friend_requests.0.is_empty() {
            settings.name = "Заявки — тест".into();
            let room_id = "3".repeat(64);
            for (seed, name, direction) in [
                (71, "Входящий друг", RequestState::Incoming),
                (73, "Исходящий друг", RequestState::Outgoing),
            ] {
                let identity = iroh::SecretKey::from_bytes(&[seed; 32]).public();
                settings.friend_requests.record(
                    &room_id,
                    Friend {
                        name: name.into(),
                        address: identity.into(),
                        room_peer: identity.to_string(),
                        token: "t".repeat(43),
                    },
                    direction,
                );
            }
            crate::storage::save_json(&profile_path, &settings)?;
        }
        crate::run_interface(paths)?;
        let settings: super::super::Settings =
            serde_json::from_slice(&std::fs::read(profile_path)?)?;
        anyhow::ensure!(
            settings
                .friend_requests
                .0
                .iter()
                .filter(|request| matches!(
                    request.state,
                    RequestState::Incoming | RequestState::Outgoing
                ))
                .count()
                == 2,
            "Synthetic requests changed"
        );
        anyhow::ensure!(
            settings.friends.is_empty() && settings.last_invite.is_empty(),
            "Fixture unexpectedly established a friendship or joined a room"
        );
        Ok(())
    }
}
